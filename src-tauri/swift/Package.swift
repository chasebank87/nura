// swift-tools-version:5.10
// The iOS build of the Swift bridge. Xcode compiles it from gen/apple/project.yml and links it with
// the Rust static library, which calls these functions by their `@_cdecl("ns_*")` names.
// The Mac does not use this file: build.rs compiles `shared` and `macos` with swiftc.
import PackageDescription

let package = Package(
    name: "NuraBridge",
    platforms: [.iOS(.v17)],
    products: [.library(name: "NuraBridge", type: .static, targets: ["NuraBridge"])],
    targets: [.target(name: "NuraBridge", path: ".", sources: ["shared", "ios"])]
)
