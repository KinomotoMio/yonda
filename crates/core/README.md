# Core

The same on every platform, and reaching nothing outside the process. Every decision Yonda
makes is here, with the interfaces through which it asks for what it cannot do itself.

- No `cfg` for a platform, no `libc`, no `unsafe`.
- No files, environment, sockets or programs: `std::{os, env, fs, net, process}` are out.
- No dependency but `serde`, `serde_json` and `yonda-protocol`.
- Tested here, with no platform in the test.

`cargo test -p yonda-rules` checks the first three. A change here is a change for every
platform at once: see [docs/architecture.md](../../docs/architecture.md).
