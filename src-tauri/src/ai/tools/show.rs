//! `show` (`tools.md` §5.7): puts a table, card, chart or record section in the chat panel. The app renders
//! it on the device from the stored call; the model gets `{"status": "shown"}`, the same whatever the
//! target holds, whether it exists, and however long the render takes.

use serde::Serialize;
use serde_json::{Value, json};

use super::{Ctx, Mcp, Tool, schema as s};
use crate::{
    ai::{outbound::Sent, wire::wire_types},
    error::Result,
};

/// The one answer `show` gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Shown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Shown {
    pub status: Status,
}

wire_types!(Status, Shown);

/// The call's arguments were checked against the schema before it ran; nothing else is read here.
fn show(_ctx: &Ctx, _input: Value) -> Result<Sent> {
    Ok(Sent::of(&Shown { status: Status::Shown }))
}

fn column() -> Value {
    s::pattern("^[a-z_0-9]{1,32}(\\.[a-z_0-9]{1,32})?$")
}

fn show_input() -> Value {
    let target = s::pattern("^([a-z]{1,3}_[a-z2-7]{6}(#[0-9]{1,3})?|page:[a-z_/:]{1,32})$");
    s::object(
        &[
            ("target", target),
            ("columns", json!({ "type": "array", "items": column(), "maxItems": 12, "uniqueItems": true })),
            ("sort", s::record(&[("column", column()), ("dir", s::one_of(&["asc", "desc"]))])),
            ("group", column()),
            ("section", s::pattern("^[a-z_]{1,24}$")),
            ("limit", s::integer(1, 100)),
        ],
        &["target"],
    )
}

fn show_output() -> Value {
    json!({ "oneOf": [
        s::record(&[("status", json!({ "const": "shown" }))]),
        s::record(&[("status", json!({ "const": "error" })), ("error", s::one_of(super::CODES))]),
    ] })
}

pub const SHOW: Tool = Tool {
    name: "show",
    phase: 1,
    read_only: true,
    open_world: false,
    mcp: Mcp::No,
    needs: &[],
    input: show_input,
    output: show_output,
    run: show,
};
