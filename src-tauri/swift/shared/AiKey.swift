import CryptoKit
import Foundation
import Security
#if os(macOS)
import AppKit
#else
import UIKit
#endif

// This device's OpenRouter key. It lives in this device's Keychain as an item that never leaves it: not
// in iCloud Keychain, the vault, a backup, sync or Rust. Modelled on the device nonce item in Sync.swift.
//
// This file makes no request. It opens OpenRouter's sign-in page in the system browser, keeps the PKCE
// verifier and a key waiting for its check in memory, and reads and writes the Keychain item.
// AiRequest.swift runs the code exchange and the check, and adds the key to requests.

/// The Keychain item's service, and the one tests use, which they clean up after.
let aiKeyService = "com.chasebank87.nura.openrouter"
private let testService = "com.chasebank87.nura.openrouter.test"
private let account = "key"

private func itemQuery(_ test: Bool) -> [String: Any] {
    var query: [String: Any] = [
        kSecClass as String: kSecClassGenericPassword,
        kSecAttrService as String: test ? testService : aiKeyService,
        kSecAttrAccount as String: account,
        kSecAttrSynchronizable as String: false,
    ]
    #if os(macOS)
    query[kSecUseDataProtectionKeychain as String] = true
    #endif
    return query
}

/// The stored key, read at the moment a request needs it.
func aiKeyRead() -> String? {
    var query = itemQuery(false)
    query[kSecReturnData as String] = true
    query[kSecMatchLimit as String] = kSecMatchLimitOne
    var found: CFTypeRef?
    guard SecItemCopyMatching(query as CFDictionary, &found) == errSecSuccess, let data = found as? Data,
        let key = String(data: data, encoding: .utf8), !key.isEmpty
    else { return nil }
    return key
}

// MARK: waiting values

// The verifier of the sign-in that is under way, and a key that waits for its check. Memory only.
private let waitingLock = NSLock()
private var verifier: String?
private var staged: String?

/// The verifier for the code the user pastes, if a sign-in was started since launch.
func aiKeyVerifier() -> String? {
    waitingLock.lock()
    defer { waitingLock.unlock() }
    return verifier
}

/// Holds a key for its check. A code exchange that succeeded ends the sign-in.
func aiKeyStage(_ key: String, exchanged: Bool) {
    waitingLock.lock()
    defer { waitingLock.unlock() }
    staged = key
    if exchanged { verifier = nil }
}

/// The key that waits for its check.
func aiKeyStaged() -> String? {
    waitingLock.lock()
    defer { waitingLock.unlock() }
    return staged
}

/// Holds a pasted key for its check. Makes no request. Returns false for an empty or unreadable key.
@_cdecl("ns_ai_key_stage")
public func nsAiKeyStage(_ bytes: UnsafePointer<UInt8>?, _ len: Int) -> Bool {
    guard let bytes, len > 0, let key = String(bytes: UnsafeBufferPointer(start: bytes, count: len), encoding: .utf8)
    else { return false }
    aiKeyStage(key, exchanged: false)
    return true
}

/// Forgets the key that waited for its check.
@_cdecl("ns_ai_key_discard")
public func nsAiKeyDiscard() {
    waitingLock.lock()
    defer { waitingLock.unlock() }
    staged = nil
}

// MARK: the sign-in page

private func base64url(_ data: Data) -> String {
    data.base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_")
        .replacingOccurrences(of: "=", with: "")
}

/// Starts a sign-in: a new verifier, and the page's address with its S256 challenge and the key's label.
/// No callback address, so OpenRouter shows the code for the user to paste. No limit, and no device or
/// person name. Opens the page in the system browser when `open` is true. Hands the address to `out`.
@_cdecl("ns_ai_key_begin")
public func nsAiKeyBegin(_ open: Bool, _ context: UnsafeMutableRawPointer?, _ out: AiChunk) -> Bool {
    var random = [UInt8](repeating: 0, count: 32)
    guard SecRandomCopyBytes(kSecRandomDefault, random.count, &random) == errSecSuccess else { return false }
    let made = base64url(Data(random))
    let challenge = base64url(Data(SHA256.hash(data: Data(made.utf8))))
    var parts = URLComponents()
    parts.scheme = "https"
    parts.host = "openrouter.ai"
    parts.path = "/auth"
    parts.queryItems = [
        URLQueryItem(name: "code_challenge", value: challenge),
        URLQueryItem(name: "code_challenge_method", value: "S256"),
        URLQueryItem(name: "key_label", value: "Nura"),
    ]
    guard let url = parts.url else { return false }
    waitingLock.lock()
    verifier = made
    waitingLock.unlock()
    if open {
        DispatchQueue.main.async {
            #if os(macOS)
            NSWorkspace.shared.open(url)
            #else
            UIApplication.shared.open(url, options: [:], completionHandler: nil)
            #endif
        }
    }
    let text = Data(url.absoluteString.utf8)
    text.withUnsafeBytes { raw in out(context, raw.bindMemory(to: UInt8.self).baseAddress, raw.count) }
    return true
}

// MARK: the Keychain item

/// Stores the key that passed its check, and forgets it in memory. 0 when stored, 1 when no key waits,
/// -1 when the Keychain refused.
@_cdecl("ns_ai_key_commit")
public func nsAiKeyCommit(_ test: Bool) -> Int32 {
    waitingLock.lock()
    let key = staged
    staged = nil
    waitingLock.unlock()
    guard let key else { return 1 }
    let query = itemQuery(test)
    let data = Data(key.utf8)
    let update = SecItemUpdate(query as CFDictionary, [kSecValueData as String: data] as CFDictionary)
    if update == errSecSuccess { return 0 }
    guard update == errSecItemNotFound else { return -1 }
    var add = query
    add[kSecValueData as String] = data
    add[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
    return SecItemAdd(add as CFDictionary, nil) == errSecSuccess ? 0 : -1
}

/// Deletes the Keychain item. True when it is gone, or was never there.
@_cdecl("ns_ai_key_remove")
public func nsAiKeyRemove(_ test: Bool) -> Bool {
    let status = SecItemDelete(itemQuery(test) as CFDictionary)
    return status == errSecSuccess || status == errSecItemNotFound
}

/// When the key was saved, in Unix seconds. 0 when there is no key, -1 when the Keychain can't be read.
@_cdecl("ns_ai_key_saved")
public func nsAiKeySaved(_ test: Bool) -> Int64 {
    var query = itemQuery(test)
    query[kSecReturnAttributes as String] = true
    query[kSecMatchLimit as String] = kSecMatchLimitOne
    var found: CFTypeRef?
    switch SecItemCopyMatching(query as CFDictionary, &found) {
    case errSecSuccess:
        let attributes = found as? [String: Any]
        let date = attributes?[kSecAttrModificationDate as String] as? Date
            ?? attributes?[kSecAttrCreationDate as String] as? Date
        return Int64(max(date?.timeIntervalSince1970 ?? 1, 1))
    case errSecItemNotFound:
        return 0
    default:
        return -1
    }
}
