import AppKit
import CryptoKit
import CryptoTokenKit
import Foundation
import LocalAuthentication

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

@_cdecl("ns_se_available")
public func nsSeAvailable() -> Bool {
    SecureEnclave.isAvailable
        && LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
}

/// Creates a Secure Enclave key that is bound to the fingerprints enrolled now.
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

/// Runs key agreement inside the Secure Enclave. macOS asks for a fingerprint.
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
        switch error.code {
        case .userCancel, .appCancel, .systemCancel, .userFallback, .notInteractive: return cancelled
        case .biometryNotAvailable, .biometryNotEnrolled, .biometryLockout: return unavailable
        case .authenticationFailed: return failed
        default: return failed
        }
    } catch let error as TKError where error.code == .canceledByUser {
        return cancelled
    } catch let error as TKError where error.code == .corruptedData {
        // The Enclave refuses a changed key this way. A fingerprint change is expected to look the
        // same; task 2.2 confirms that by hand. The message must fit both.
        return invalidated
    } catch {
        return failed
    }
}

private var observers: [NSObjectProtocol] = []

/// Calls back when the Mac sleeps, locks its screen or switches user. The event is always 0, "lock now"
/// (`lifecycle::Event` in src-tauri/src/lifecycle.rs).
@_cdecl("ns_watch_session")
public func nsWatchSession(_ callback: @escaping @convention(c) (Int32) -> Void) {
    let workspace = NSWorkspace.shared.notificationCenter
    for name in [NSWorkspace.willSleepNotification, NSWorkspace.screensDidSleepNotification,
                 NSWorkspace.sessionDidResignActiveNotification] {
        observers.append(workspace.addObserver(forName: name, object: nil, queue: nil) { _ in callback(0) })
    }
    observers.append(DistributedNotificationCenter.default().addObserver(
        forName: Notification.Name("com.apple.screenIsLocked"), object: nil, queue: nil) { _ in callback(0) })
}
