import Foundation

// The only network code in Nura. It runs only when the user turns on the plan file download in
// Settings, and only for paths that src/records/cms/download.rs has already checked. The request
// carries the path and nothing else: no cookies, no cache, no query string, no customer value.

private let host = "www.cms.gov"
private let scheme = "https"
private let limit: Int64 = 100 * 1024 * 1024
private let seconds: TimeInterval = 120

// Outcomes shared with src/records/cms/download.rs. A reply sets the HTTP status instead.
private let failed: Int32 = -1
private let redirected: Int32 = -2
private let tooLarge: Int32 = -3
private let timedOut: Int32 = -4
private let refusedPath: Int32 = -5

// The paths that may be asked for. These match LANDSCAPE_PAGE, PBP_PAGE and ZIPS in download.rs.
private let landscapePage = "/medicare/coverage/prescription-drug-coverage"
private let pbpPage =
    "/data-research/statistics-trends-and-reports/medicare-advantagepart-d-contract-and-enrollment-data/benefits-data/pbp-benefits-"
private let zips = "/files/zip/"

/// One of the two release pages, or one zip under /files/zip/. The Rust side checks the same rule
/// first. This repeats it, so no other caller and no redirect can widen it.
private func pathAllowed(_ path: String) -> Bool {
    guard path.hasPrefix("/"), !path.contains("?"), !path.contains("#"), !path.contains("%"),
        !path.contains("\\"), !path.contains("//"), !path.contains("..")
    else { return false }
    let plain = { (c: Character) in c.isASCII && (c.isLetter || c.isNumber) }
    if path == landscapePage { return true }
    if path.hasPrefix(pbpPage) {
        let year = path.dropFirst(pbpPage.count)
        return year.count == 4 && year.allSatisfy { $0.isASCII && $0.isNumber }
    }
    if path.hasPrefix(zips) {
        let name = path.dropFirst(zips.count)
        return name.count > 4 && name.count <= 120 && name.lowercased().hasSuffix(".zip")
            && name.first.map(plain) == true && name.allSatisfy { plain($0) || "-_.".contains($0) }
    }
    return false
}

/// Only HTTPS to the one host, on the default port, with no user name or password, for an allowed
/// path with no query string or fragment.
private func allowed(_ url: URL) -> Bool {
    guard url.scheme?.lowercased() == scheme, url.host?.lowercased() == host, url.port == nil,
        url.user == nil, url.password == nil,
        let parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
        parts.percentEncodedQuery == nil, parts.percentEncodedFragment == nil
    else { return false }
    return pathAllowed(parts.percentEncodedPath)
}

/// A path the Rust side checked.
private func address(_ path: String) -> URL? {
    guard pathAllowed(path) else { return nil }
    var parts = URLComponents()
    parts.scheme = scheme
    parts.host = host
    parts.path = path
    guard let url = parts.url, allowed(url) else { return nil }
    return url
}

private final class Transfer: NSObject, URLSessionDataDelegate {
    let head: Bool
    var body = Data()
    var response: HTTPURLResponse?
    var outcome: Int32 = 0
    let done = DispatchSemaphore(value: 0)

    init(head: Bool) { self.head = head }

    func urlSession(
        _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void
    ) {
        guard let url = request.url, allowed(url) else {
            outcome = redirected
            task.cancel()
            completionHandler(nil)
            return
        }
        completionHandler(request)
    }

    func urlSession(
        _ session: URLSession, dataTask: URLSessionDataTask, didReceive response: URLResponse,
        completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
    ) {
        self.response = response as? HTTPURLResponse
        if let url = response.url, !allowed(url) {
            outcome = redirected
            completionHandler(.cancel)
        } else if !head && response.expectedContentLength > limit {
            outcome = tooLarge
            completionHandler(.cancel)
        } else {
            completionHandler(.allow)
        }
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        guard outcome == 0 else { return }
        if Int64(body.count + data.count) > limit {
            outcome = tooLarge
            dataTask.cancel()
            return
        }
        body.append(data)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        if let error, outcome == 0 {
            outcome = (error as? URLError)?.code == .timedOut ? timedOut : failed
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
    config.timeoutIntervalForRequest = seconds
    config.timeoutIntervalForResource = seconds
    config.waitsForConnectivity = false
    config.httpAdditionalHeaders = ["User-Agent": "Nura"]
    config.tlsMinimumSupportedProtocolVersion = .TLSv12
    return URLSession(configuration: config, delegate: delegate, delegateQueue: nil)
}

@_cdecl("ns_cms_free")
public func nsCmsFree(_ bytes: UnsafeMutablePointer<UInt8>?) { free(bytes) }

/// For tests of the redirect rule. Network code never runs here.
@_cdecl("ns_cms_allowed")
public func nsCmsAllowed(_ text: UnsafePointer<CChar>) -> Bool {
    guard let url = URL(string: String(cString: text)) else { return false }
    return allowed(url)
}

/// Requests one path. `status` gets the HTTP status, or a negative outcome above. `size` gets the
/// Content-Length or -1, and `modified` the Last-Modified header as a C string. A GET returns the
/// body, which the caller frees with `ns_cms_free`. It blocks for up to 120 seconds.
@_cdecl("ns_cms_request")
public func nsCmsRequest(
    _ path: UnsafePointer<CChar>, _ head: Bool, _ status: UnsafeMutablePointer<Int32>,
    _ size: UnsafeMutablePointer<Int64>, _ modified: UnsafeMutablePointer<CChar>, _ modifiedCap: Int,
    _ len: UnsafeMutablePointer<Int>
) -> UnsafeMutablePointer<UInt8>? {
    status.pointee = refusedPath
    size.pointee = -1
    len.pointee = 0
    if modifiedCap > 0 { modified.pointee = 0 }
    guard let url = address(String(cString: path)) else { return nil }
    var request = URLRequest(url: url)
    request.httpMethod = head ? "HEAD" : "GET"
    request.httpShouldHandleCookies = false
    request.setValue("Nura", forHTTPHeaderField: "User-Agent")
    let transfer = Transfer(head: head)
    let open = session(transfer)
    open.dataTask(with: request).resume()
    transfer.done.wait()
    open.invalidateAndCancel()
    guard transfer.outcome == 0, let response = transfer.response else {
        status.pointee = transfer.outcome == 0 ? failed : transfer.outcome
        return nil
    }
    status.pointee = Int32(response.statusCode)
    size.pointee = response.expectedContentLength
    if let date = response.value(forHTTPHeaderField: "Last-Modified") {
        let bytes = Array(date.utf8.prefix(max(modifiedCap - 1, 0)))
        for (at, byte) in bytes.enumerated() { modified[at] = CChar(bitPattern: byte) }
        if modifiedCap > 0 { modified[bytes.count] = 0 }
    }
    if head { return nil }
    let body = transfer.body
    guard let out = malloc(max(body.count, 1))?.assumingMemoryBound(to: UInt8.self) else {
        status.pointee = failed
        return nil
    }
    body.copyBytes(to: out, count: body.count)
    len.pointee = body.count
    return out
}
