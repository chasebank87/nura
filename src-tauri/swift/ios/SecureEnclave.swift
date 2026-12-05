import Foundation

// Status codes shared with src/vault/touch.rs.
private let unavailable: Int32 = 1

// Face ID comes later: it needs NSFaceIDUsageDescription and its own enrollment per device.
// Until then iOS reports no biometric unlock, so the vault never offers it.

@_cdecl("ns_se_available")
public func nsSeAvailable() -> Bool { false }

@_cdecl("ns_se_create")
public func nsSeCreate(
    _ blob: UnsafeMutablePointer<UInt8>, _ blobCap: Int, _ blobLen: UnsafeMutablePointer<Int>,
    _ pub: UnsafeMutablePointer<UInt8>, _ pubCap: Int, _ pubLen: UnsafeMutablePointer<Int>
) -> Int32 { unavailable }

@_cdecl("ns_se_agree")
public func nsSeAgree(
    _ blob: UnsafePointer<UInt8>, _ blobLen: Int,
    _ peer: UnsafePointer<UInt8>, _ peerLen: Int,
    _ reason: UnsafePointer<CChar>,
    _ out: UnsafeMutablePointer<UInt8>, _ outCap: Int
) -> Int32 { unavailable }
