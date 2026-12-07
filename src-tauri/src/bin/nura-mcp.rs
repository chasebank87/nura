//! `nura-mcp`, the MCP relay other AI apps on the Mac launch (spec §9.2). It ships signed beside the app in
//! `Nura.app/Contents/MacOS/`. There is no MCP on iOS.

fn main() {
    #[cfg(target_os = "macos")]
    nura_lib::mcp_helper();
}
