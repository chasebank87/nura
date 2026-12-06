import Foundation
import Security

// The assistant's network code. It reaches one host, on five fixed routes, and only for bodies that
// src/ai/transport.rs hands it, which only src/ai/outbound.rs can build. Swift moves bytes: it adds the
// key from this device's Keychain and the title header, and returns what came back. No cookies, no
// cache, no stored credentials, no redirects.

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

// The routes that may be asked for. These match `Route` in transport.rs. The code exchange carries
// no key; ticket 09 calls it from Swift. Only the model list has a query, and only this fixed one.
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

// MARK: the key

// The key lives in this device's Keychain, never in iCloud Keychain, the vault or Rust. Ticket 09's
// AiKey.swift writes the item; this file only reads it, at the moment a request needs it.

private let keyService = "com.chasebank87.nura.openrouter"
private let keyAccount = "key"

private func storedKey() -> String? {
    var query: [String: Any] = [
        kSecClass as String: kSecClassGenericPassword,
        kSecAttrService as String: keyService,
        kSecAttrAccount as String: keyAccount,
        kSecAttrSynchronizable as String: false,
        kSecReturnData as String: true,
        kSecMatchLimit as String: kSecMatchLimitOne,
    ]
    #if os(macOS)
    query[kSecUseDataProtectionKeychain as String] = true
    #endif
    var found: CFTypeRef?
    guard SecItemCopyMatching(query as CFDictionary, &found) == errSecSuccess, let data = found as? Data,
        let key = String(data: data, encoding: .utf8), !key.isEmpty
    else { return nil }
    return key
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
    guard let url = address(method, target) else { return nil }
    // A POST carries a body and a GET none.
    guard (method == "POST") == (bodyLen > 0), bodyLen >= 0, bodyLen == 0 || body != nil else { return nil }
    guard bodyLen <= limitOut else {
        status.pointee = bodyTooLarge
        return nil
    }
    var request = URLRequest(url: url)
    request.httpMethod = method
    request.httpShouldHandleCookies = false
    request.setValue("Nura", forHTTPHeaderField: "User-Agent")
    request.setValue("Nura", forHTTPHeaderField: "X-OpenRouter-Title")
    if url.path != exchange {
        guard let key = storedKey() else {
            status.pointee = noKey
            return nil
        }
        request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
    }
    if let body, bodyLen > 0 {
        request.httpBody = Data(bytes: body, count: bodyLen)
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
        status.pointee = cancelled
        return nil
    }
    task.resume()
    transfer.done.wait()
    runningLock.lock()
    running[id] = nil
    runningLock.unlock()
    open.invalidateAndCancel()
    transfer.lock.lock()
    defer { transfer.lock.unlock() }
    retryAfter.pointee = transfer.retryAfter
    guard transfer.outcome == 0 else {
        status.pointee = transfer.outcome
        return nil
    }
    status.pointee = transfer.status == 0 ? failed : transfer.status
    let error = transfer.error
    guard transfer.status != 200, !error.isEmpty,
        let out = malloc(error.count)?.assumingMemoryBound(to: UInt8.self)
    else { return nil }
    error.copyBytes(to: out, count: error.count)
    errorLen.pointee = error.count
    return out
}
