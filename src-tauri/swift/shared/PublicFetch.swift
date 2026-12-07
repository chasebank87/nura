import Foundation

// Market news and CMS market files. It runs only when the user turns on Market news in Settings, and
// only for addresses that src/ai/news/fetch.rs has already checked. A request is a GET of a fixed
// address with this device's cached ETag and Last-Modified: no cookies, no cache, no customer value.

private let cmsHost = "www.cms.gov"
private let registerHost = "www.federalregister.gov"
private let scheme = "https"
private let fileLimit: Int64 = 20 * 1024 * 1024
private let feedLimit: Int64 = 2 * 1024 * 1024
private let seconds: TimeInterval = 120

// Outcomes shared with src/ai/news/fetch.rs. A reply sets the HTTP status instead.
private let failed: Int32 = -1
private let redirected: Int32 = -2
private let tooLarge: Int32 = -3
private let timedOut: Int32 = -4
private let refusedAddress: Int32 = -5

// The addresses that may be asked for. These match fetch.rs.
private let newsroom = "/newsroom/rss-feeds"
private let register =
    "/api/v1/documents.json?conditions%5Bagencies%5D%5B%5D=centers-for-medicare-medicaid-services&conditions%5Btype%5D%5B%5D=RULE&conditions%5Btype%5D%5B%5D=PRORULE&conditions%5Btype%5D%5B%5D=NOTICE&conditions%5Bterm%5D=%22Medicare+Advantage%22&order=newest&per_page=100"
private let hub =
    "/data-research/statistics-trends-and-reports/medicare-advantagepart-d-contract-and-enrollment-data"
private let pages = [
    newsroom,
    hub,
    hub + "/monthly-ma-enrollment-state/county/contract",
    hub + "/ma-state-county-penetration",
    "/medicare/health-drug-plans/part-c-d-performance-data",
]
private let zips = "/files/zip/"

private func plain(_ segment: Substring) -> Bool {
    !segment.isEmpty && segment.count <= 120
        && segment.allSatisfy { $0.isASCII && ($0.isLowercase || $0.isNumber || $0 == "-") }
}

/// `name-YYYY-MM`, such as `ma-enrollment-scc-2026-11`.
private func monthly(_ segment: Substring, _ name: String) -> Bool {
    guard segment.hasPrefix(name + "-") else { return false }
    let date = Array(segment.dropFirst(name.count + 1))
    return date.count == 7 && date[4] == "-"
        && date.enumerated().allSatisfy { $0.offset == 4 || ($0.element.isASCII && $0.element.isNumber) }
}

/// A month's release page under the hub, or a crosswalk page.
private func releasePage(_ path: String) -> Bool {
    guard path.hasPrefix(hub + "/") else { return false }
    let segments = path.dropFirst(hub.count + 1).split(separator: "/", omittingEmptySubsequences: false)
    guard let last = segments.last, segments.count <= 4, segments.allSatisfy(plain) else { return false }
    return monthly(last, "ma-enrollment-scc") || monthly(last, "ma-state-county-penetration")
        || last.contains("crosswalk")
}

/// The Rust side checks the same rule first. This repeats it, so no other caller and no redirect can
/// widen it.
private func pathAllowed(_ host: String, _ path: String) -> Bool {
    if host == registerHost { return path == register }
    guard host == cmsHost, path.hasPrefix("/"), !path.contains("?"), !path.contains("#"),
        !path.contains("%"), !path.contains("\\"), !path.contains("//"), !path.contains("..")
    else { return false }
    if pages.contains(path) || releasePage(path) { return true }
    if path.hasPrefix(zips) {
        let name = path.dropFirst(zips.count)
        let ok = { (c: Character) in c.isASCII && (c.isLetter || c.isNumber) }
        return name.count > 4 && name.count <= 120 && name.lowercased().hasSuffix(".zip")
            && name.first.map(ok) == true && name.allSatisfy { ok($0) || "-_.".contains($0) }
    }
    return false
}

private func target(_ url: URL) -> (String, String)? {
    guard url.scheme?.lowercased() == scheme, let host = url.host?.lowercased(), url.port == nil,
        url.user == nil, url.password == nil,
        let parts = URLComponents(url: url, resolvingAgainstBaseURL: false),
        parts.percentEncodedFragment == nil
    else { return nil }
    var path = parts.percentEncodedPath
    if let query = parts.percentEncodedQuery { path += "?" + query }
    return (host, path)
}

/// Only HTTPS to one of the two hosts, on the default port, for an allowed address.
private func allowed(_ url: URL) -> Bool {
    guard let (host, path) = target(url) else { return false }
    return pathAllowed(host, path)
}

private func address(_ host: String, _ path: String) -> URL? {
    guard pathAllowed(host, path), let url = URL(string: scheme + "://" + host + path), allowed(url)
    else { return nil }
    return url
}

private final class Transfer: NSObject, URLSessionDataDelegate {
    let limit: Int64
    var body = Data()
    var response: HTTPURLResponse?
    var outcome: Int32 = 0
    let done = DispatchSemaphore(value: 0)

    init(limit: Int64) { self.limit = limit }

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
        } else if response.expectedContentLength > limit {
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

private func copy(_ text: String?, _ out: UnsafeMutablePointer<CChar>, _ cap: Int) {
    guard cap > 0 else { return }
    let bytes = Array((text ?? "").utf8.prefix(cap - 1))
    for (at, byte) in bytes.enumerated() { out[at] = CChar(bitPattern: byte) }
    out[bytes.count] = 0
}

/// A validator from the cache, sent back as it came: printable ASCII only.
private func validator(_ text: UnsafePointer<CChar>) -> String? {
    let value = String(cString: text)
    guard !value.isEmpty, value.count <= 200, value.allSatisfy({ $0.isASCII && !$0.isNewline }) else {
        return nil
    }
    return value
}

@_cdecl("ns_public_free")
public func nsPublicFree(_ bytes: UnsafeMutablePointer<UInt8>?) { free(bytes) }

/// GETs one address. `status` gets the HTTP status (304 when the cached copy is current), or a negative
/// outcome above. A 200 returns the body, which the caller frees with `ns_public_free`, and its ETag and
/// Last-Modified as C strings. A zip may be 20 MB, a feed or page 2 MB. It blocks for up to 120 seconds.
@_cdecl("ns_public_get")
public func nsPublicGet(
    _ host: UnsafePointer<CChar>, _ path: UnsafePointer<CChar>, _ etag: UnsafePointer<CChar>,
    _ modified: UnsafePointer<CChar>, _ status: UnsafeMutablePointer<Int32>,
    _ etagOut: UnsafeMutablePointer<CChar>, _ etagCap: Int, _ modifiedOut: UnsafeMutablePointer<CChar>,
    _ modifiedCap: Int, _ len: UnsafeMutablePointer<Int>
) -> UnsafeMutablePointer<UInt8>? {
    status.pointee = refusedAddress
    len.pointee = 0
    copy(nil, etagOut, etagCap)
    copy(nil, modifiedOut, modifiedCap)
    let pathText = String(cString: path)
    guard let url = address(String(cString: host), pathText) else { return nil }
    var request = URLRequest(url: url)
    request.httpMethod = "GET"
    request.httpShouldHandleCookies = false
    request.setValue("Nura", forHTTPHeaderField: "User-Agent")
    if let tag = validator(etag) { request.setValue(tag, forHTTPHeaderField: "If-None-Match") }
    if let date = validator(modified) { request.setValue(date, forHTTPHeaderField: "If-Modified-Since") }
    let transfer = Transfer(limit: pathText.hasPrefix(zips) ? fileLimit : feedLimit)
    let open = session(transfer)
    open.dataTask(with: request).resume()
    transfer.done.wait()
    open.invalidateAndCancel()
    guard transfer.outcome == 0, let response = transfer.response else {
        status.pointee = transfer.outcome == 0 ? failed : transfer.outcome
        return nil
    }
    status.pointee = Int32(response.statusCode)
    guard response.statusCode == 200 else { return nil }
    copy(response.value(forHTTPHeaderField: "ETag"), etagOut, etagCap)
    copy(response.value(forHTTPHeaderField: "Last-Modified"), modifiedOut, modifiedCap)
    let body = transfer.body
    guard let out = malloc(max(body.count, 1))?.assumingMemoryBound(to: UInt8.self) else {
        status.pointee = failed
        return nil
    }
    body.copyBytes(to: out, count: body.count)
    len.pointee = body.count
    return out
}
