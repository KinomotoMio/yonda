# Adapters

What one platform or one technology supplies, behind an interface of the core.

- `yonda-unix`: macOS and Linux. The `ssh` program, a Unix socket, libproc, libc, the
  environment. Its first lines list what the core asks of a platform.
- `yonda-direct`: QUIC, for video.

Another platform is another crate here. An adapter is told what to do and does not decide:
a decision another platform would have to repeat belongs in the core. See
[docs/architecture.md](../../docs/architecture.md#the-seams-what-the-core-asks-for) for every
interface there is to implement.
