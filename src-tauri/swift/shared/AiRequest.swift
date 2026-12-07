import Foundation
import Security

// The assistant's network code. It reaches one host, on five fixed routes, and only for bodies that
// src/ai/transport.rs hands it, which only src/ai/outbound.rs can build. Swift moves bytes: it adds the
// key from this device's Keychain and the title header, and returns what came back. No cookies, no
// cache, no stored credentials, no redirects. The key itself lives in AiKey.swift.

private let host = "openrouter.ai"
private let scheme = "https"
private let limitOut = 2 * 1024 * 1024
private let limitIn: Int64 = 4 * 1024 * 1024
/// How long the error body of a failed reply may be. Rust reads a fixed code from it and drops it.
private let limitError = 64 * 1024
/// To the first byte, and then between bytes. A stream sends keep-alive lines while the model works.
private let idleSeconds: TimeInterval = 45
private let totalSeconds: TimeInterval = 180

// Outcomes shared with src/ai/transport.rs. A reply sets the HTTP status instead.
private let failed: Int32 = -1
private let redirected: Int32 = -2
private let tooLarge: Int32 = -3
private let timedOut: Int32 = -4
private let refusedRoute: Int32 = -5
private let bodyTooLarge: Int32 = -6
private let noKey: Int32 = -7
private let cancelled: Int32 = -8

// The routes that may be asked for. These match `Route` in transport.rs, apart from the code exchange,
// which carries no key and which this file runs itself (`ns_ai_key_exchange`). Only the model list has a
// query, and only this fixed one.
private let chat = "/api/v1/chat/completions"
private let exchange = "/api/v1/auth/keys"
private let modelsQuery = "supported_parameters=tools,structured_outputs&zdr=true"
private let routes: [(method: String, path: String, query: String?)] = [
    ("POST", chat, nil),
    ("GET", "/api/v1/key", nil),
    ("POST", exchange, nil),
    ("GET", "/api/v1/endpoints/zdr", nil),
    ("GET", "/api/v1/models", modelsQuery),
]

private func routeAllowed(_ method: String, _ path: String, _ query: String?) -> Bool {
    routes.contains { $0.method == method && $0.path == path && $0.query == query }
}

/// Only HTTPS to the one host, on the default port, with no user name or password, for a listed path
/// with its listed query, if any, and no fragment.
private func allowed(_ method: String, _ url: URL) -> Bool {
    guard url.scheme?.lowercased() == scheme, url.host?.lowercased() == host, url.port == nil,
        url.user == nil, url.password == nil,
        let parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
        parts.percentEncodedFragment == nil
    else { return false }
    return routeAllowed(method, parts.percentEncodedPath, parts.percentEncodedQuery)
}

/// The URL for a request target, a path with an optional `?query`, if it is a listed route.
private func address(_ method: String, _ target: String) -> URL? {
    let split = target.split(separator: "?", maxSplits: 1, omittingEmptySubsequences: false)
    let path = String(split[0])
    let query = split.count > 1 ? String(split[1]) : nil
    guard routeAllowed(method, path, query) else { return nil }
    var parts = URLComponents()
    parts.scheme = scheme
    parts.host = host
    parts.percentEncodedPath = path
    parts.percentEncodedQuery = query
    guard let url = parts.url, allowed(method, url) else { return nil }
    return url
}

// MARK: the transfer

/// Hands bytes to Rust during a call: `context` is what Rust passed for this call only.
public typealias AiChunk = @convention(c) (UnsafeMutableRawPointer?, UnsafePointer<UInt8>?, Int) -> Void

private final class Transfer: NSObject, URLSessionDataDelegate {
    let context: UnsafeMutableRawPointer?
    let chunk: AiChunk
    let method: String
    /// Held while a chunk goes to Rust, so a cancel that returns means no chunk follows. Recursive, so
    /// Rust may cancel from inside its own callback.
    let lock = NSRecursiveLock()
    var outcome: Int32 = 0
    var status: Int32 = 0
    var retryAfter: Int32 = -1
    var received: Int64 = 0
    var error = Data()
    let done = DispatchSemaphore(value: 0)

    init(method: String, context: UnsafeMutableRawPointer?, chunk: @escaping AiChunk) {
        self.method = method
        self.context = context
        self.chunk = chunk
    }

    /// Sets the outcome unless one is set. Returns whether it was this call that set it.
    @discardableResult
    func stop(_ code: Int32) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        guard outcome == 0 else { return false }
        outcome = code
        return true
    }

    func urlSession(
        _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void
    ) {
        // Every redirect is refused, even one to the same route.
        stop(redirected)
        task.cancel()
        completionHandler(nil)
    }

    func urlSession(
        _ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
        completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
    ) {
        let http = response as? HTTPURLResponse
        lock.lock()
        status = Int32(http?.statusCode ?? 0)
        if let wait = http?.value(forHTTPHeaderField: "Retry-After").flatMap({ Int32($0) }), (0...3600).contains(wait) {
            retryAfter = wait
        }
        lock.unlock()
        if let url = response.url, !allowed(method, url) {
            stop(redirected)
            completionHandler(.cancel)
        } else if response.expectedContentLength > limitIn {
            stop(tooLarge)
            completionHandler(.cancel)
        } else {
            completionHandler(.allow)
        }
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        lock.lock()
        defer { lock.unlock() }
        guard outcome == 0 else { return }
        received += Int64(data.count)
        if received > limitIn {
            outcome = tooLarge
            dataTask.cancel()
            return
        }
        if status != 200 {
            error.append(data.prefix(max(limitError - error.count, 0)))
            return
        }
        data.withUnsafeBytes { raw in chunk(context, raw.bindMemory(to: UInt8.self).baseAddress, raw.count) }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        if let error {
            stop((error as? URLError)?.code == .timedOut ? timedOut : failed)
        }
        done.signal()
    }
}

/// A session that keeps nothing: no cookies, no cache, no stored credentials.
private func session(_ delegate: Transfer) -> URLSession {
    let config = URLSessionConfiguration.ephemeral
    config.httpCookieAcceptPolicy = .never
    config.httpShouldSetCookies = false
    config.httpCookieStorage = nil
    config.urlCache = nil
    config.urlCredentialStorage = nil
    config.requestCachePolicy = .reloadIgnoringLocalAndRemoteCacheData
    config.timeoutIntervalForRequest = idleSeconds
    config.timeoutIntervalForResource = totalSeconds
    config.waitsForConnectivity = false
    config.httpAdditionalHeaders = ["User-Agent": "Nura"]
    config.tlsMinimumSupportedProtocolVersion = .TLSv12
    return URLSession(configuration: config, delegate: delegate, delegateQueue: nil)
}

// MARK: cancelling

private let runningLock = NSLock()
private var running: [UInt64: (Transfer, URLSessionTask)] = [:]
/// Ids cancelled before their request started. Kept short: Rust cancels only ids it is about to run.
private var cancelledEarly: Set<UInt64> = []

/// Cancels one request. No chunk for it reaches Rust once this returns.
@_cdecl("ns_ai_cancel")
public func nsAiCancel(_ id: UInt64) {
    runningLock.lock()
    let found = running[id]
    if found == nil {
        if cancelledEarly.count > 64 { cancelledEarly.removeAll() }
        cancelledEarly.insert(id)
    }
    runningLock.unlock()
    guard let (transfer, task) = found else { return }
    transfer.stop(cancelled)
    task.cancel()
}

@_cdecl("ns_ai_free")
public func nsAiFree(_ bytes: UnsafeMutablePointer<UInt8>?) { free(bytes) }

// MARK: tests

/// For tests of the route rule. Network code never runs here.
@_cdecl("ns_ai_allowed")
public func nsAiAllowed(_ method: UnsafePointer<CChar>, _ text: UnsafePointer<CChar>) -> Bool {
    guard let url = URL(string: String(cString: text)) else { return false }
    return allowed(String(cString: method), url)
}

/// For the test that a redirect is refused: hands the delegate a redirect to the same route and returns
/// the outcome it set, or 0 if it followed. The task is never started.
@_cdecl("ns_ai_redirect_outcome")
public func nsAiRedirectOutcome() -> Int32 {
    guard let url = address("POST", chat),
        let response = HTTPURLResponse(url: url, statusCode: 307, httpVersion: nil, headerFields: nil)
    else { return 0 }
    let none: AiChunk = { _, _, _ in }
    let transfer = Transfer(method: "POST", context: nil, chunk: none)
    let open = session(transfer)
    let task = open.dataTask(with: URLRequest(url: url))
    var followed = false
    transfer.urlSession(open, task: task, willPerformHTTPRedirection: response, newRequest: URLRequest(url: url)) {
        followed = $0 != nil
    }
    open.invalidateAndCancel()
    return followed ? 0 : transfer.outcome
}

// MARK: the request

/// What one request ended with: the HTTP status or a negative outcome above, the Retry-After seconds or
/// -1, and up to 64 KB of a failed reply's body.
private struct Ended {
    var status: Int32
    var retryAfter: Int32 = -1
    var error = Data()
}

/// Sends one request and blocks until it ends. `bearer` is the key to send, if any. `id` names it for
/// `ns_ai_cancel`. A 200 reply's bytes go to `chunk` as they arrive.
private func send(
    _ id: UInt64, _ method: String, _ url: URL, _ body: Data?, bearer: String?, _ context: UnsafeMutableRawPointer?,
    _ chunk: @escaping AiChunk
) -> Ended {
    var request = URLRequest(url: url)
    request.httpMethod = method
    request.httpShouldHandleCookies = false
    request.setValue("Nura", forHTTPHeaderField: "User-Agent")
    request.setValue("Nura", forHTTPHeaderField: "X-OpenRouter-Title")
    if let bearer {
        request.setValue("Bearer \(bearer)", forHTTPHeaderField: "Authorization")
    }
    if let body, !body.isEmpty {
        request.httpBody = body
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
    }
    let transfer = Transfer(method: method, context: context, chunk: chunk)
    let open = session(transfer)
    let task = open.dataTask(with: request)
    runningLock.lock()
    let early = cancelledEarly.remove(id) != nil
    if !early { running[id] = (transfer, task) }
    runningLock.unlock()
    if early {
        open.invalidateAndCancel()
        return Ended(status: cancelled)
    }
    task.resume()
    transfer.done.wait()
    runningLock.lock()
    running[id] = nil
    runningLock.unlock()
    open.invalidateAndCancel()
    transfer.lock.lock()
    defer { transfer.lock.unlock() }
    guard transfer.outcome == 0 else { return Ended(status: transfer.outcome, retryAfter: transfer.retryAfter) }
    let status = transfer.status == 0 ? failed : transfer.status
    return Ended(status: status, retryAfter: transfer.retryAfter, error: status == 200 ? Data() : transfer.error)
}

/// Sends one request and blocks until it ends, for up to 180 seconds. `id` names it for `ns_ai_cancel`.
/// `target` is a listed path, with the model list's fixed query.
/// A 200 reply's bytes go to `chunk` as they arrive. Any other status keeps up to 64 KB of its body,
/// returned for the caller to free with `ns_ai_free`. `status` gets the HTTP status or a negative outcome
/// above, and `retryAfter` the Retry-After seconds or -1.
@_cdecl("ns_ai_request")
public func nsAiRequest(
    _ id: UInt64, _ method: UnsafePointer<CChar>, _ target: UnsafePointer<CChar>, _ body: UnsafePointer<UInt8>?,
    _ bodyLen: Int, _ context: UnsafeMutableRawPointer?, _ chunk: AiChunk, _ status: UnsafeMutablePointer<Int32>,
    _ retryAfter: UnsafeMutablePointer<Int32>, _ errorLen: UnsafeMutablePointer<Int>
) -> UnsafeMutablePointer<UInt8>? {
    status.pointee = refusedRoute
    retryAfter.pointee = -1
    errorLen.pointee = 0
    let method = String(cString: method)
    let target = String(cString: target)
    // The code exchange runs only through `ns_ai_key_exchange`, which never hands the key to Rust.
    guard let url = address(method, target), url.path != exchange else { return nil }
    // A POST carries a body and a GET none.
    guard (method == "POST") == (bodyLen > 0), bodyLen >= 0, bodyLen == 0 || body != nil else { return nil }
    guard bodyLen <= limitOut else {
        status.pointee = bodyTooLarge
        return nil
    }
    guard let key = aiKeyRead() else {
        status.pointee = noKey
        return nil
    }
    let data = body.map { Data(bytes: $0, count: bodyLen) }
    let ended = send(id, method, url, data, bearer: key, context, chunk)
    status.pointee = ended.status
    retryAfter.pointee = ended.retryAfter
    guard ended.status > 0, ended.status != 200, !ended.error.isEmpty,
        let out = malloc(ended.error.count)?.assumingMemoryBound(to: UInt8.self)
    else { return nil }
    ended.error.copyBytes(to: out, count: ended.error.count)
    errorLen.pointee = ended.error.count
    return out
}

// MARK: connecting a key

// The code exchange and the check of a new key. Their replies hold a key, so they stay here: the exchange
// keeps its key in AiKey.swift's memory, and the check hands Rust only the key's limits.

private let noVerifier: Int32 = -9
private let malformed: Int32 = -10

/// Collects a reply's bytes in Swift.
private final class Collected {
    var data = Data()
}

private let collect: AiChunk = { context, bytes, len in
    guard let context, let bytes, len > 0 else { return }
    let box = Unmanaged<Collected>.fromOpaque(context).takeUnretainedValue()
    if box.data.count + len <= Int(limitIn) { box.data.append(bytes, count: len) }
}

/// A one-off request whose whole reply stays in Swift.
private func fetch(_ method: String, _ target: String, _ body: Data?, bearer: String?) -> (Int32, Data) {
    guard let url = address(method, target) else { return (refusedRoute, Data()) }
    let box = Collected()
    let context = Unmanaged.passUnretained(box).toOpaque()
    let ended = withExtendedLifetime(box) { send(0, method, url, body, bearer: bearer, context, collect) }
    return (ended.status, ended.status == 200 ? box.data : Data())
}

/// Trades the code the user pasted for a key, with the verifier of the sign-in this device started. The
/// key waits in memory for its check; it never reaches Rust. Returns 200 when a key waits, the HTTP status
/// of a refused code, -9 when no sign-in was started, -10 for a reply with no key, or another outcome.
@_cdecl("ns_ai_key_exchange")
public func nsAiKeyExchange(_ bytes: UnsafePointer<UInt8>?, _ len: Int) -> Int32 {
    guard let bytes, len > 0, let code = String(bytes: UnsafeBufferPointer(start: bytes, count: len), encoding: .utf8)
    else { return malformed }
    guard let verifier = aiKeyVerifier() else { return noVerifier }
    let request: [String: String] = ["code": code, "code_verifier": verifier, "code_challenge_method": "S256"]
    guard let body = try? JSONSerialization.data(withJSONObject: request) else { return malformed }
    let (status, reply) = fetch("POST", exchange, body, bearer: nil)
    guard status == 200 else { return status }
    guard let json = try? JSONSerialization.jsonObject(with: reply) as? [String: Any],
        let key = json["key"] as? String, !key.isEmpty
    else { return malformed }
    aiKeyStage(key, exchanged: true)
    return 200
}

/// Asks OpenRouter about the key that waits for its check, with that key. A 200 hands Rust only the key's
/// limits and kind, as JSON with `limit`, `limit_remaining`, `limit_reset`, `expires_at`,
/// `is_management_key` and `is_provisioning_key` (the earlier name). Returns the HTTP status or an outcome; -7 when no key waits.
@_cdecl("ns_ai_key_check")
public func nsAiKeyCheck(_ context: UnsafeMutableRawPointer?, _ out: AiChunk) -> Int32 {
    guard let key = aiKeyStaged() else { return noKey }
    let (status, reply) = fetch("GET", "/api/v1/key", nil, bearer: key)
    guard status == 200 else { return status }
    guard let json = try? JSONSerialization.jsonObject(with: reply) as? [String: Any],
        let data = json["data"] as? [String: Any]
    else { return malformed }
    var kept: [String: Any] = [:]
    for name in [
        "limit", "limit_remaining", "limit_reset", "expires_at", "is_management_key", "is_provisioning_key",
    ] {
        kept[name] = data[name] ?? NSNull()
    }
    guard let text = try? JSONSerialization.data(withJSONObject: kept) else { return malformed }
    text.withUnsafeBytes { raw in out(context, raw.bindMemory(to: UInt8.self).baseAddress, raw.count) }
    return 200
}
