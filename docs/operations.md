# Running Nightwire

## Another computer

Use a trusted LAN or VPN with direct TCP connectivity between both machines. On the host, run `ip -brief address` to find the interface the guest can reach. Pick a specific address. For example, if the host has `192.168.1.20` on the LAN, run the following from its source checkout.

```sh
./target/release/nightwire host "Release review" --name Alex --bind 192.168.1.20:4100
```

The guest uses the same address and port on their machine.

```sh
./target/release/nightwire join 192.168.1.20:4100 --name Lee
```

Use `[IPv6-address]:port` for IPv6. The host can request port `0` for an available port. Check **F3** for the assigned port. Keep the room private and allow inbound TCP from trusted peers only. There is no rendezvous service, NAT traversal or public relay. A wildcard address is rejected.

Send the code separately over a trusted channel. The prompt hides input. Keep the code out of shell commands, screenshots and shared logs. Close **F3** with **Esc** after sharing. Use `/rotate` if the clipboard or code was exposed. This invalidates old codes for future joins. Review the roster and use `/kick NAME` to remove an unexpected connection.

## Recovery

| Symptom | Action |
| --- | --- |
| Cannot bind or connect | Confirm the IP belongs to the host and the port is free. Check the guest route, host firewall and Wi-Fi client isolation. |
| Code does not match the host | Stop. Confirm the host address and request a fresh invitation privately. A new host process generates a new certificate. |
| Invalid invitation | The host may have changed the code. Quit and join with the current invitation. |
| Name in use | Names are case-insensitive. Pick another name, or wait for the old connection to time out. |
| Offline | The screen shows the last known state. Guests can press **Ctrl+R** to retry the same invitation. Review the new log. Nightwire retains the unsent draft and never automatically replays messages. |
| Host closed | A new host starts an empty room with a new code. There is no failover or transcript to restore. |
| Function keys captured by the desktop | Use `/invite`, `/help` and `/status`. Set `NO_COLOR=1` for monochrome. Use at least 68 columns to reveal the code. |

Press **Ctrl+C** twice for a normal shutdown. Nightwire restores the terminal on normal exit, SIGINT, SIGTERM and SIGHUP. If the process is forcibly killed and terminal input is hidden, type `reset` and press Enter.

## Protocol and trust

1. The host creates an ephemeral certificate for `nightwire.invalid` and a 16-byte random token. The 64-character invitation is unpadded URL-safe Base64 of the 32-byte certificate SHA-256 digest followed by the token.
2. The server sends its public DER certificate before TLS. The guest checks the pin from the invitation and uses that certificate as the sole [rustls trust anchor](https://docs.rs/rustls/latest/rustls/struct.RootCertStore.html). Standard [TLS 1.3](https://www.rfc-editor.org/rfc/rfc8446.html) negotiation and name checks still run. The fixed name needs no DNS lookup.
3. Only after TLS completes does the guest send the name and token. The host compares tokens, checks capacity and reserves a unique name. The guest receives the current question, roster and up to 100 recent entries.
4. A four-byte big-endian byte count precedes each frame. After the certificate, frames carry JSON inside TLS. The server assigns connection IDs, timestamps and log order. Only the local host can start or end a check, replace the invitation or remove guests.

TLS protects each guest’s connection to the host. The host reads and redistributes messages. Any participant can take screenshots or save text. A display name cannot prove a person’s identity. The room is held in process memory, which may appear in swap or crash dumps. Departed guests can keep their own copies. Do not use a check as formal release authorization.

| Bound | Value |
| --- | --- |
| People and recent log | 12 including host, 100 entries including joins and decisions |
| Name | 1–16 ASCII letters, digits, dots, underscores or hyphens. Start with a letter or digit. |
| Title, question, hold, chat | 48, 120, 80 and 1024 UTF-8 bytes respectively |
| Certificate, client frame, server frame | 4 KiB, 4 KiB, 256 KiB |
| Concurrent TCP sessions including pending handshakes | 32 |
| Per guest | 25 incoming requests per five-second window including heartbeats. Excess closes the connection. |
| Outgoing queue | 48 events per participant. A full queue drops the slow connection. |
| Setup, write, heartbeat, read timeout | 8, 5, 8 and 26 seconds respectively |

## Build and verify

The Linux build uses Rust 1.101.0, Cargo, a C toolchain, Make and CMake. The smoke and packaging scripts use Python 3.12 or newer and the standard library. From the repository root, run the following.

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
python3 scripts/check-terminal.py target/release/nightwire
```

The tests exercise real loopback sockets, invitation validation, concurrent broadcasts, membership limits, voting, stale questions, cancellation, reconnects and keyboard editing. The Python script drives two actual processes in Linux pseudo-terminals. It checks the hidden prompt, a hold followed by two ready votes, bracketed paste, disconnection and terminal cleanup. The [README image](room.png) captures a four-process local session with sample conversation in a VTE terminal.

### A small timing check

```sh
cargo test --release --locked tcp_delivery_time -- --nocapture
```

One run on Nobara 44, x86-64, Ryzen 9 8945HX, Rust 1.101.0 measured a median of **89 µs** and a maximum of **103 µs** for 20 sequential 128-byte chat messages. The timer starts at the sending guest’s command queue and stops after all three event receivers have the update. Two guests use established loopback TLS connections in the same process as the host. The test excludes setup, terminal rendering, human input and real network latency. Actual network latency depends on the route and host workload.

## Linux package

From a checkout, `python3 scripts/package.py` builds and checks the archive for the current Linux architecture. CI builds the x86-64 archive on Ubuntu 24.04. The executable uses the host’s glibc. Build from source if your distribution reports an incompatible library version.

For x86-64, put the archive and checksum in the same directory. For a local build this is `target/`. Extract into a fresh directory.

```sh
sha256sum -c nightwire-linux-x86_64.tar.gz.sha256 &&
  mkdir nightwire-release &&
  tar -xzf nightwire-linux-x86_64.tar.gz -C nightwire-release &&
  cd nightwire-release &&
  ./nightwire --version
```

The checksum detects a mismatch with the supplied digest. Obtain both files from a trusted source. Start a room with `./nightwire host --name Alex` and follow the [two-terminal walkthrough](../README.md#try-two-terminals).
