# Nightwire

**Can we roll out the release?** Three people are ready. Jules is waiting for a backup checksum. Press **F2** to see who is holding the release and why, even after the message has scrolled away.

![A Nightwire terminal with four people discussing a rollout. Three are ready and Jules has a hold on the backup checksum.](docs/room.png)

Nightwire is a Linux terminal chat room for up to 12 people on a trusted network. The host starts one process and invites the team. Guests can read the last 100 entries. Closing the host ends the room. Nightwire writes no transcript to disk.

I built the [original Windows Forms chat](https://github.com/NamSyntax/WinForm-TCPChat/tree/a3b79d64b3ee94fa5e1bf9c80fad5dc679ebfb6d) as an undergraduate computer networking exercise in 2023. This rewrite keeps its TCP broadcast model and adds encrypted connections, a shared readiness check and a keyboard interface.

## Try two terminals

Use Linux with an interactive UTF-8 terminal. Start with at least 80 columns and 24 rows. From the repository root, build with stable Rust, a C compiler, Make and CMake.

```sh
cargo build --locked --release
./target/release/nightwire host "Release review" --name Alex
```

**Using a Linux archive?** Verify its [checksum](docs/operations.md#linux-package), extract it and run `./nightwire host "Release review" --name Alex` in the extracted directory. Use `./nightwire` for the guest too.

1. Press **F3** or type `/invite` and press Enter. The host shows a join command and a 64-character code. Leave this screen open.
2. In another terminal, run the displayed join command with your local binary path. For example, if the displayed address is `127.0.0.1:4100`, run `./target/release/nightwire join 127.0.0.1:4100 --name Lee`. Use the actual port from F3.
3. Paste only the code into the hidden prompt and press Enter. Press **Esc** on the host to return to chat. Both windows show **Lee joined**.
4. Send a message in either window. Both see the same entry, including the sender.

For two computers, [bind the host to a LAN or VPN address](docs/operations.md#another-computer). The default `127.0.0.1` works only on one machine.

## Make a decision together

Type each command into the indicated chat window and press Enter.

| Who | Command | What everyone sees |
| --- | --- | --- |
| Alex | `/ask Ready to ship?` | A new question with two people waiting |
| Alex | `/ready` | One ready, one waiting |
| Lee | `/hold Backup still running` | One hold with a reason in **F2** |
| Lee | `/ready` | **All 2 ready** |
| Alex | `/end` | The final count in the room log |

A late arrival starts with no answer. If anyone leaves, the host cancels the check so a missing person can never turn a hold into unanimous consent. Ask again when the team is back. The team still makes the decision. Nightwire never triggers a deployment.

## Keyboard guide

| Key or command | Effect |
| --- | --- |
| **F1** or `/help` | Show commands available to you |
| **F2** or `/status` | Show names, answers and the full text of each hold |
| `/undo` | Withdraw your answer |
| **Page Up**, **Page Down**, **Esc** | Browse earlier messages, scroll help or return to live chat |
| `/find TEXT` | Filter recent entries by name or content. Esc clears the filter. |
| **Home**, **End**, **Left**, **Right**, **Ctrl+U** | Move within a draft or clear it |
| `//` | Send a literal leading slash, as in `//ready` |
| **Ctrl+R** | Reconnect after a guest disconnects. Check the log before resending. |
| **Ctrl+C** twice or `/exit` then **Y** | Leave. Exiting as host closes the room for everyone. |

The host can use `/rotate` to replace the invitation for future joins or `/kick Lee` to remove Lee and rotate the code in one step. Send invitations through a private channel. Anyone with the current code can join and see recent messages. Names are chosen by the participants. The host can read all traffic.

## How a check reaches the team

![The host opens a check locally. A guest sends a hold with the check ID over TLS and the room sends the updated roll call to both terminals.](docs/architecture.svg)

[Editable Excalidraw diagram](docs/architecture.excalidraw) · [Design choices and roadmap](docs/design.md) · [Networking, recovery and verification](docs/operations.md)

The host runs the room in `src/room.rs`. Each guest connects through `src/net.rs` using TLS 1.3 over TCP. A reply carries the ID of the check the guest saw. The room rejects late replies to an earlier question and sends everyone the same updated roster. The terminal renders it in `src/screen.rs`.

**Author** [NamSyntax](https://github.com/NamSyntax) · [namsyntax@gmail.com](mailto:namsyntax@gmail.com) · **Student ID** `20H1120232`
