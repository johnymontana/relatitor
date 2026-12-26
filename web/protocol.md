# Live inspection protocol v1

Inspection starts disabled. A trusted developer action creates a ticket for
one app, exact HTTP(S) origin, top frame, document, tab and connection.
Use tab zero for a direct mount. A Chrome bridge must derive routing identity
from the browser and check it against the authorized inspected document.
A ticket is bound to a dedicated port. Neither a source name nor a tab ID
authorizes a read. Never persist tickets, traffic or errors.

Use `serve` at the owner and `connect` at the inspector. When handing off
a port between same-origin windows use `receivePort` with the specific sender
and exact origin, then `transfer` once the expected document is ready. This
listener handles only the transfer. It cannot run a query. Reject opaque
origins, wildcard targets and arbitrary frames. Same-origin JavaScript can
already access the application. Use a trusted development origin, a local
bundle and a restrictive CSP. The host must enforce all read restrictions
inside the owning worker, even with a valid port.

[Declarations](protocol.d.ts) specify every field. [Executable fixtures](protocol.test.js)
cover both structured clone and JSON-only transport. All envelopes include
`v`, `connection` and `type`. Unknown fields, versions and operations fail
closed. A v1 consumer sends one hello with the exact ticket. The owner
answers welcome with a fixed list of at most eight registrations. Each
has an opaque id, positive generation, kind, display name and capabilities.
The required read capability and optional explain, safe, change and trace
capabilities apply to that incarnation only. Renegotiate on replacement.

| Direction | Message | Semantics |
| --- | --- | --- |
| Client → owner | read, explain | Increasing request number, source id and generation, statement and typed parameter JSON. No engine options. |
| Client → owner | control | Pause, resume or clear an already authorized trace. Cannot grant consent. |
| Client → owner | cancel | Abort a request by number. Late answers are ignored. |
| Owner → client | result, error | Echo request and incarnation. Wire is the original Rust ResultSet JSON string, or null for control. Errors are fixed categories. |
| Owner → client | change, trace | Source-local sequence plus connection-wide delivery number. Trace defaults to no text. |
| Client → owner | ack | Release one notification slot. |
| Either | detach | Drop access, abort pending work and discard caches. |

Leave parameter and result JSON strings intact through relays to preserve
64-bit IDs. Rust decodes nested values. Each peer checks the frame shape and
UTF-8 JSON size. Limits are 8 MiB encoded frames, 64 KiB statement, 256 KiB
parameter map, eight concurrent calls and 120 requests per rolling second.
At 64 unacknowledged events normal delivery returns false. Eight reserved
slots allow trace state transitions before disconnect. Surface sequence gaps.
The caller waits 10 seconds for welcome and 35 seconds for a read. The
default session lasts five minutes, at most thirty. Expiry, detach,
navigation, message errors and port closure revoke access. Relays must
propagate disconnect. Cancellation cannot preempt synchronous Wasm work.
Require independent owner-side deadlines, budgets and transaction checks.
