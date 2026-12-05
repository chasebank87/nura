import Foundation

// Scanning comes to iOS in M5 (VisionKit document camera, spec ticket 18). Until then every call
// answers "nothing here": Rust reads a null result as a file it can't open or a page it can't read.

@_cdecl("ns_scan_free")
public func nsScanFree(_ bytes: UnsafeMutablePointer<UInt8>?) { free(bytes) }

@_cdecl("ns_scan_open")
public func nsScanOpen(_ bytes: UnsafePointer<UInt8>, _ len: Int, _ count: UnsafeMutablePointer<Int>) -> UnsafeMutableRawPointer? {
    count.pointee = 0
    return nil
}

@_cdecl("ns_scan_close")
public func nsScanClose(_ handle: UnsafeMutableRawPointer) {}

@_cdecl("ns_scan_page")
public func nsScanPage(_ handle: UnsafeMutableRawPointer, _ index: Int, _ len: UnsafeMutablePointer<Int>) -> UnsafeMutablePointer<UInt8>? {
    len.pointee = 0
    return nil
}

@_cdecl("ns_scan_halt")
public func nsScanHalt(_ on: Bool) {}

@_cdecl("ns_scan_read")
public func nsScanRead(
    _ bytes: UnsafePointer<UInt8>, _ len: Int, _ turn: Int32, _ auto: Bool, _ outLen: UnsafeMutablePointer<Int>
) -> UnsafeMutablePointer<UInt8>? {
    outLen.pointee = 0
    return nil
}

@_cdecl("ns_scan_again")
public func nsScanAgain(
    _ bytes: UnsafePointer<UInt8>, _ len: Int, _ boxes: UnsafePointer<Double>, _ count: Int,
    _ outLen: UnsafeMutablePointer<Int>
) -> UnsafeMutablePointer<UInt8>? {
    outLen.pointee = 0
    return nil
}

@_cdecl("ns_scan_cover")
public func nsScanCover(
    _ bytes: UnsafePointer<UInt8>, _ len: Int, _ boxes: UnsafePointer<Double>, _ count: Int,
    _ outLen: UnsafeMutablePointer<Int>
) -> UnsafeMutablePointer<UInt8>? {
    outLen.pointee = 0
    return nil
}

// Hardware scanners: ICScannerDevice does not exist on iOS, so there are never any.

@_cdecl("ns_scan_devices_run")
public func nsScanDevicesRun(_ on: Bool) {}

/// The same JSON as the Mac sends with no scanners, so the page shows an empty list.
@_cdecl("ns_scan_devices_state")
public func nsScanDevicesState(_ len: UnsafeMutablePointer<Int>) -> UnsafeMutablePointer<UInt8>? {
    let json = Data(#"{"state":"idle","problem":null,"scanners":[],"waiting":0}"#.utf8)
    guard let out = malloc(json.count)?.assumingMemoryBound(to: UInt8.self) else { return nil }
    json.copyBytes(to: out, count: json.count)
    len.pointee = json.count
    return out
}

@_cdecl("ns_scan_devices_scan")
public func nsScanDevicesScan(_ id: UnsafePointer<CChar>) {}

@_cdecl("ns_scan_devices_stop")
public func nsScanDevicesStop() {}

@_cdecl("ns_scan_camera_menu")
public func nsScanCameraMenu() {}

@_cdecl("ns_scan_devices_take")
public func nsScanDevicesTake(_ len: UnsafeMutablePointer<Int>) -> UnsafeMutablePointer<UInt8>? {
    len.pointee = 0
    return nil
}
