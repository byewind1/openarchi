# Local read-only plugins and external providers

Original Apache-2.0 examples. `openarchi-quantities.json` and independently loaded
`example-quantities.json` are declarations for the same validated in-process
`authored_quantities` operation. They do not run external programs.

In **Plugins and jobs…**, read a declaration and explicitly enable it. Commands
appear here and in **Find command…**, using the current project/story/candidate.
No AI key, complete taskbook or network is required for these core quantities.
Disable/re-enable retains original results without duplicate registration.

`example-zone-program.json` uses the finite external `stdio-json-v1` protocol.
Its original standalone source is `tools/zone-program-provider` in the repository.
Build that Rust crate separately using its Cargo.lock (offline works after the
normal dependency cache exists). It has no OpenArchi/Rust ABI or private-project
dependency. No executable is installed or run just by reading this declaration.
Choose its executable, **Read executable identity**, inspect the absolute path
and SHA256, then **Authorize and enable reviewed executable**. Running a command
is a separate action. Each run verifies the approved bytes and stages that exact
file; changed bytes require new explicit review. Re-reading the exact same
declaration and authorizing again updates only its local path/SHA, preserving
old results and the registration count. Declaration/version/permission changes
require a separate supported migration and are currently rejected. This is an ordinary OS-account
process, NOT a sandbox or a restriction on what an untrusted program can do.
Authorize only a program you trust; the host supplies no model mutation handle.

The provider reads a finite immutable Zone/mass snapshot and declared functional
requirements. It returns authored quantities and exact purpose-label candidates,
row totals and differences. Name matches are unverified, duplicate labels are
ambiguous, absent requirements/areas remain unknown. Every Zone remains without
an approved assignment; this does not decide satisfaction or compliance.

Schema/API version1 has optional provider metadata; versions/dependencies are
positive exact integers, namespaced IDs cannot shadow core commands. The exact
permission list is derived from operations: read_authored_geometry, optionally
read_program and execute_local_program. Results are strictly typed, identity and
input-bound, and checked against shared authored definitions. Unsupported
commands, fields and permission combinations reject.

Limits: 4096 objects/2 MiB input, 4 MiB artifacts, 64 original requests/project
without eviction; external binaries32 MiB, declared timeout100–30000ms, at most
256 stdout frames/4 MiB per frame/8 MiB stream budget, retained stdout/stderr64 KiB
each with original byte counts. Progress is monotonic geometry-item progress.
The intent precedes single dispatch. Capture preserves exit/timeout/cancel/error
identity; cancelled/timed-out/malformed/late results do not overwrite a model.
Owned child groups are stopped and waited; process separation is not containment.
Restart never respawns unresolved intents; a cancellation request after loss of
worker ownership is not proof that an unknown external process stopped.

Default public MCP can list plugin commands, list project job IDs and read
original records, even without the provider. `read_plugin_job` uses artifact
`record` (default) or `process` for bounded untrusted diagnostics, contiguous hex
pages and content SHA256. Reads do not dispatch/cancel jobs or renew write
authority. The CLI example `read_plugin_job` reads exports or the original store.

Export a new record JSON when moving a project. It includes project input and
local program identity; process diagnostics remain separate readable artifacts.
Automatic native/repository bundling, archival capacity, generic remote
execution/cancellation, robust application-crash ownership recovery and full
platform/performance acceptance remain required software work. This is a finite
provider example, not an arbitrary solver ecosystem or completed V4.
