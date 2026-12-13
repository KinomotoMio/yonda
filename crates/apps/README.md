# Programs

What people, agents and other languages reach Yonda through.

- `yonda-cli`: the `yonda` command. Arguments in, text or JSON out.
- `yonda-ffi`: the core's types mirrored for Swift (UniFFI). Every function passes
  straight through.
- `yonda-bindgen`: generates the Swift bindings. A build tool.

A program chooses the adapter for the platform it is built for, and holds no platform code
and no decision of its own. See [docs/architecture.md](../../docs/architecture.md).
