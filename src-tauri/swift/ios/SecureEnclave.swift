import CryptoKit
import CryptoTokenKit
import Foundation
import LocalAuthentication
import Security

// Face ID (or Touch ID on an iPad that has it) through the same Secure Enclave wrap as the Mac
// (src-tauri/swift/macos/Bridge.swift and src-tauri/src/vault/touch.rs). Each device enrolls its own key;
// pairing never carries it.

// Status codes shared with src/vault/touch.rs.
private let ok: Int32 = 0
private let unavailable: Int32 = 1
private let cancelled: Int32 = 2
private let invalidated: Int32 = 3
private let failed: Int32 = 4
private let damaged: Int32 = 5

private func copy(_ data: Data, _ out: UnsafeMutablePointer<UInt8>, _ cap: Int, _ len: UnsafeMutablePointer<Int>) -> Bool {
    guard data.count <= cap else { return false }
    data.copyBytes(to: out, count: data.count)
    len.pointee = data.count
    return true
}

private func biometryReady() -> Bool {
    LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
}

private func status(of error: LAError) -> Int32 {
    switch error.code {
    case .userCancel, .appCancel, .systemCancel, .userFallback, .notInteractive: return cancelled
    case .biometryNotAvailable, .biometryNotEnrolled, .biometryLockout: return unavailable
    default: return failed
    }
}

/// Which biometric this device has, for wording: 0 none, 1 Touch ID, 2 Face ID, 3 Optic ID.
@_cdecl("ns_se_kind")
public func nsSeKind() -> Int32 {
    let context = LAContext()
    _ = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
    switch context.biometryType {
    case .touchID: return 1
    case .faceID: return 2
    case .opticID: return 3
    default: return 0
    }
}

#if !targetEnvironment(simulator)

@_cdecl("ns_se_available")
public func nsSeAvailable() -> Bool {
    SecureEnclave.isAvailable && biometryReady()
}

/// Creates a Secure Enclave key that is bound to the faces or fingerprints enrolled now.
@_cdecl("ns_se_create")
public func nsSeCreate(
    _ blob: UnsafeMutablePointer<UInt8>, _ blobCap: Int, _ blobLen: UnsafeMutablePointer<Int>,
    _ pub: UnsafeMutablePointer<UInt8>, _ pubCap: Int, _ pubLen: UnsafeMutablePointer<Int>
) -> Int32 {
    guard nsSeAvailable() else { return unavailable }
    guard let access = SecAccessControlCreateWithFlags(
        nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, [.privateKeyUsage, .biometryCurrentSet], nil)
    else { return failed }
    do {
        let key = try SecureEnclave.P256.KeyAgreement.PrivateKey(accessControl: access)
        let fits = copy(key.dataRepresentation, blob, blobCap, blobLen)
            && copy(key.publicKey.x963Representation, pub, pubCap, pubLen)
        return fits ? ok : failed
    } catch { return failed }
}

/// Runs key agreement inside the Secure Enclave. iOS asks for a face or a finger.
@_cdecl("ns_se_agree")
public func nsSeAgree(
    _ blob: UnsafePointer<UInt8>, _ blobLen: Int,
    _ peer: UnsafePointer<UInt8>, _ peerLen: Int,
    _ reason: UnsafePointer<CChar>,
    _ out: UnsafeMutablePointer<UInt8>, _ outCap: Int
) -> Int32 {
    guard let peerKey = try? P256.KeyAgreement.PublicKey(x963Representation: Data(bytes: peer, count: peerLen))
    else { return damaged }
    let context = LAContext()
    context.localizedReason = String(cString: reason)
    context.localizedFallbackTitle = ""
    // A past unlock must never satisfy this request.
    context.touchIDAuthenticationAllowableReuseDuration = 0
    do {
        let key = try SecureEnclave.P256.KeyAgreement.PrivateKey(
            dataRepresentation: Data(bytes: blob, count: blobLen), authenticationContext: context)
        let secret = try key.sharedSecretFromKeyAgreement(with: peerKey)
        return secret.withUnsafeBytes { raw in
            guard raw.count == outCap else { return failed }
            UnsafeMutableRawBufferPointer(start: out, count: outCap).copyMemory(from: raw)
            return ok
        }
    } catch let error as LAError {
        return status(of: error)
    } catch let error as TKError where error.code == .canceledByUser {
        return cancelled
    } catch let error as TKError where error.code == .corruptedData {
        // The Enclave refuses a key whose enrolled faces or fingers changed this way, as on the Mac.
        return invalidated
    } catch {
        return failed
    }
}

#else

// The Simulator has no Secure Enclave. To test Face ID there, the same calls keep a software P-256 key in
// the Simulator's Keychain behind the same biometric access control. This code is not in device builds.

private let simulatorService = "com.chasebank87.nura.simulator-biometric"
private let simulatorTag = Data("SIM1".utf8)

@_cdecl("ns_se_available")
public func nsSeAvailable() -> Bool { biometryReady() }

@_cdecl("ns_se_create")
public func nsSeCreate(
    _ blob: UnsafeMutablePointer<UInt8>, _ blobCap: Int, _ blobLen: UnsafeMutablePointer<Int>,
    _ pub: UnsafeMutablePointer<UInt8>, _ pubCap: Int, _ pubLen: UnsafeMutablePointer<Int>
) -> Int32 {
    guard nsSeAvailable() else { return unavailable }
    guard let access = SecAccessControlCreateWithFlags(
        nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, [.biometryCurrentSet], nil)
    else { return failed }
    let key = P256.KeyAgreement.PrivateKey()
    let account = UUID().uuidString
    let add: [String: Any] = [
        kSecClass as String: kSecClassGenericPassword,
        kSecAttrService as String: simulatorService,
        kSecAttrAccount as String: account,
        kSecAttrAccessControl as String: access,
        kSecValueData as String: key.rawRepresentation,
    ]
    guard SecItemAdd(add as CFDictionary, nil) == errSecSuccess else { return failed }
    let fits = copy(simulatorTag + Data(account.utf8), blob, blobCap, blobLen)
        && copy(key.publicKey.x963Representation, pub, pubCap, pubLen)
    return fits ? ok : failed
}

@_cdecl("ns_se_agree")
public func nsSeAgree(
    _ blob: UnsafePointer<UInt8>, _ blobLen: Int,
    _ peer: UnsafePointer<UInt8>, _ peerLen: Int,
    _ reason: UnsafePointer<CChar>,
    _ out: UnsafeMutablePointer<UInt8>, _ outCap: Int
) -> Int32 {
    let data = Data(bytes: blob, count: blobLen)
    guard data.starts(with: simulatorTag),
          let account = String(data: data.dropFirst(simulatorTag.count), encoding: .utf8),
          let peerKey = try? P256.KeyAgreement.PublicKey(x963Representation: Data(bytes: peer, count: peerLen))
    else { return damaged }
    let context = LAContext()
    context.localizedReason = String(cString: reason)
    context.localizedFallbackTitle = ""
    context.touchIDAuthenticationAllowableReuseDuration = 0
    // The Simulator's Keychain doesn't enforce biometric access control, so ask for the face first.
    let done = DispatchSemaphore(value: 0)
    var refused: Error?
    var allowed = false
    context.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: context.localizedReason) { ok, error in
        allowed = ok
        refused = error
        done.signal()
    }
    done.wait()
    guard allowed else {
        if let error = refused as? LAError { return status(of: error) }
        return failed
    }
    let query: [String: Any] = [
        kSecClass as String: kSecClassGenericPassword,
        kSecAttrService as String: simulatorService,
        kSecAttrAccount as String: account,
        kSecReturnData as String: true,
        kSecMatchLimit as String: kSecMatchLimitOne,
        kSecUseAuthenticationContext as String: context,
    ]
    var found: CFTypeRef?
    switch SecItemCopyMatching(query as CFDictionary, &found) {
    case errSecSuccess: break
    case errSecUserCanceled: return cancelled
    case errSecItemNotFound: return invalidated
    case errSecAuthFailed: return failed
    default: return failed
    }
    guard let raw = found as? Data, let key = try? P256.KeyAgreement.PrivateKey(rawRepresentation: raw),
          let secret = try? key.sharedSecretFromKeyAgreement(with: peerKey)
    else { return failed }
    return secret.withUnsafeBytes { bytes in
        guard bytes.count == outCap else { return failed }
        UnsafeMutableRawBufferPointer(start: out, count: outCap).copyMemory(from: bytes)
        return ok
    }
}

#endif
