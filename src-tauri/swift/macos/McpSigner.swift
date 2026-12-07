// Code-signing identities for the MCP relay (spec §9.2). `nura-mcp` reads the signer of the app that launched
// it; Nura reads the signer of the process on the other end of its socket. Each function writes JSON
// {team, id, name, org, path, valid} and makes no request. Rust: src/ai/mcp/signer.rs.

import Darwin
import Foundation
import Security

private struct Described: Encodable {
    let team: String?
    let id: String?
    let name: String
    let org: String?
    let path: String
    let valid: Bool
}

/// "Developer ID Application: Example Inc (TEAM123456)" gives "Example Inc".
private func organization(_ summary: String) -> String {
    var text = summary
    if let colon = text.range(of: ": ") { text = String(text[colon.upperBound...]) }
    if text.hasSuffix(")"), let open = text.range(of: " (", options: .backwards) {
        text = String(text[..<open.lowerBound])
    }
    return text
}

/// The name of the outermost app bundle on a path, or the file's name.
private func appName(_ path: String) -> String {
    let parts = path.split(separator: "/")
    if let index = parts.firstIndex(where: { $0.hasSuffix(".app") }) {
        let bundlePath = "/" + parts[...index].joined(separator: "/")
        let info = Bundle(path: bundlePath)?.infoDictionary
        let named = (info?["CFBundleDisplayName"] as? String) ?? (info?["CFBundleName"] as? String)
        return named ?? String(parts[index].dropLast(4))
    }
    return parts.last.map(String.init) ?? ""
}

/// A team ID: ten capital letters and digits.
private func isTeam(_ team: String) -> Bool {
    team.count == 10 && team.allSatisfy { $0.isASCII && ($0.isUppercase || $0.isNumber) }
}

/// Whether the code is valid and signed with a certificate Apple issued to `team`. The team ID in the
/// signing information comes from the code directory, which an ad hoc signature can fill in with any text,
/// so a team counts only when the certificate chain ends at Apple and the leaf names that team. A Mac App
/// Store app is signed by Apple itself, whose signature covers the team in its code directory.
private func signedBy(_ code: SecCode, team: String) -> Bool {
    guard isTeam(team) else { return false }
    let text = """
        anchor apple generic and (certificate leaf[subject.OU] = "\(team)" or \
        certificate leaf[field.1.2.840.113635.100.6.1.9] exists)
        """ as CFString
    var requirement: SecRequirement?
    guard SecRequirementCreateWithString(text, [], &requirement) == errSecSuccess, let requirement else {
        return false
    }
    return SecCodeCheckValidity(code, [], requirement) == errSecSuccess
}

private func describe(_ code: SecCode) -> Described? {
    var found: SecStaticCode?
    guard SecCodeCopyStaticCode(code, [], &found) == errSecSuccess, let staticCode = found else { return nil }
    var url: CFURL?
    _ = SecCodeCopyPath(staticCode, [], &url)
    let path = (url as URL?)?.path ?? ""
    var info: CFDictionary?
    let flags = SecCSFlags(rawValue: kSecCSSigningInformation)
    let signing = SecCodeCopySigningInformation(staticCode, flags, &info) == errSecSuccess
    let fields = (signing ? info as? [String: Any] : nil) ?? [:]
    var org: String?
    if let certificates = fields[kSecCodeInfoCertificates as String] as? [SecCertificate],
       let leaf = certificates.first,
       let summary = SecCertificateCopySubjectSummary(leaf) as String? {
        org = organization(summary)
    }
    let team = fields[kSecCodeInfoTeamIdentifier as String] as? String
    let valid = team.map { signedBy(code, team: $0) } ?? (SecCodeCheckValidity(code, [], nil) == errSecSuccess)
    return Described(
        team: team,
        id: fields[kSecCodeInfoIdentifier as String] as? String,
        name: appName(path),
        org: org,
        path: path,
        valid: valid
    )
}

private func write(_ described: Described?, _ out: UnsafeMutablePointer<UInt8>?, _ cap: Int) -> Int {
    guard let described, let out, let json = try? JSONEncoder().encode(described), json.count <= cap else {
        return -1
    }
    json.copyBytes(to: out, count: json.count)
    return json.count
}

private func code(of token: audit_token_t) -> SecCode? {
    var token = token
    let data = Data(bytes: &token, count: MemoryLayout<audit_token_t>.size)
    var found: SecCode?
    let attributes = [kSecGuestAttributeAudit as String: data] as CFDictionary
    guard SecCodeCopyGuestWithAttributes(nil, attributes, [], &found) == errSecSuccess else { return nil }
    return found
}

/// The signer of this process's parent. The audit token comes from the parent's task name port, so the
/// check names that one process; the parent is checked again afterwards, so one that exited (and whose pid
/// could be reused) gives -1.
@_cdecl("ns_mcp_parent")
public func nsMcpParent(_ pid: Int32, _ out: UnsafeMutablePointer<UInt8>?, _ cap: Int) -> Int {
    var port: mach_port_name_t = 0
    guard task_name_for_pid(mach_task_self_, pid, &port) == KERN_SUCCESS else { return -1 }
    defer { mach_port_deallocate(mach_task_self_, port) }
    var token = audit_token_t()
    var count = mach_msg_type_number_t(MemoryLayout<audit_token_t>.size / MemoryLayout<natural_t>.size)
    let read = withUnsafeMutablePointer(to: &token) {
        $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
            task_info(port, task_flavor_t(TASK_AUDIT_TOKEN), $0, &count)
        }
    }
    guard read == KERN_SUCCESS, getppid() == pid, let found = code(of: token) else { return -1 }
    return write(describe(found), out, cap)
}

/// The signer of the process a socket peer token names.
@_cdecl("ns_mcp_peer")
public func nsMcpPeer(_ bytes: UnsafePointer<UInt8>?, _ out: UnsafeMutablePointer<UInt8>?, _ cap: Int) -> Int {
    guard let bytes else { return -1 }
    var token = audit_token_t()
    withUnsafeMutableBytes(of: &token) { $0.copyMemory(from: UnsafeRawBufferPointer(start: bytes, count: $0.count)) }
    guard let found = code(of: token) else { return -1 }
    return write(describe(found), out, cap)
}

/// This process's own signer.
@_cdecl("ns_mcp_own")
public func nsMcpOwn(_ out: UnsafeMutablePointer<UInt8>?, _ cap: Int) -> Int {
    var found: SecCode?
    guard SecCodeCopySelf([], &found) == errSecSuccess, let found else { return -1 }
    return write(describe(found), out, cap)
}
