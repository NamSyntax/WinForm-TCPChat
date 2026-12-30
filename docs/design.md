# Why a temporary release room?

A release lead asks whether a rollout can continue. One person replies “ready”, another asks for five minutes, and a third drops off the network. A few minutes later the lead needs to know whose answer is missing. The design goal is to answer that question from the live room, even if the conversation has moved on.

## Where the original app stopped

The 2023 exercise used SimpleTCP and Windows Forms. The [server](https://github.com/NamSyntax/WinForm-TCPChat/blob/a3b79d64b3ee94fa5e1bf9c80fad5dc679ebfb6d/TCPserver/Server.cs) appended each `DataReceived` string to a text box and broadcast it. The [client](https://github.com/NamSyntax/WinForm-TCPChat/blob/a3b79d64b3ee94fa5e1bf9c80fad5dc679ebfb6d/TCPclient/Client.cs) prepended its own name and sent a line. It disabled the connection controls and selected the connected state even after a failed attempt.

The useful part was the echo. When you saw your own line return, you knew it reached the server. Nightwire keeps that feedback. The room assigns names to connections, orders events and sends the sender the same update as everyone else. A returned message confirms server acceptance. It says nothing about who read it.

## Three directions considered

These are design comparisons based on published project documentation. We have no user survey or market-size evidence.

| Direction | What works well | What we would give up |
| --- | --- | --- |
| A persistent engineering inbox | [Zulip topics](https://zulip.com/help/introduction-to-topics) organize parallel conversations. History and search help people catch up across shifts. | Accounts, archival policy and an always-on service add setup. A team that needs that history is better served by an existing inbox. |
| A room with a shared live shell | [tmate](https://github.com/tmate-io/tmate) makes it possible to share a terminal. An operator could show a failed command and work on it with a teammate. | Remote terminal access is a much stronger privilege than sending a status update. Commands and logs may reveal credentials. This product would need a different permission model. |
| A temporary readiness check in chat | [ssh-chat](https://github.com/shazow/ssh-chat) demonstrates how little infrastructure a terminal conversation needs. A shared question and an explicit hold add the missing decision state for this use case. | Each guest installs Nightwire. The host has to stay online. There is one question at a time and no later audit trail. |

The third direction fits a short, synchronous window. Google’s [incident response guide](https://sre.google/workbook/incident-response/) describes the coordination work that runs alongside the technical response. Nightwire tackles a small part of that work. For incidents requiring a durable timeline, keep the authoritative record elsewhere.

## Design commitments

- **Each check has a fresh ID.** Every answer names the question. A new question clears the roster’s votes. If the question changes while someone is typing an answer, Nightwire asks for confirmation before sending.
- **A hold needs a reason.** A participant can revise their answer or withdraw it. F2 shows each person’s latest answer and full reason. Ending a check records its counts. A departure cancels the check.
- **One owner orders the room.** The host UI uses a local channel. Guest connections submit actions to the same task. Bounded [Tokio queues](https://docs.rs/tokio/latest/tokio/sync/mpsc/) isolate slow readers. Each guest receives a snapshot on entry and ordered updates afterwards.
- **One binary does both jobs.** Rust provides a native Linux executable. [Ratatui](https://ratatui.rs/) draws one terminal screen with a compact layout for narrow windows. Guest and host use the same command editor and rendering path.

We removed the Windows forms, separate client and server projects and manual port selection for local use. There is no shell execution, file sharing, persistent account, automated approval or invisible resend. Adding any of these would change what a guest can do or what the host retains.

## Roadmap

1. **Test constrained networks.** Measure recovery across a real VPN and a sleeping laptop. Track the first visible disconnect and when a guest can rejoin. Keep cancellation on departure.
2. **Try a line-oriented interface with screen readers.** A plain append-only view may work better than a redrawn screen. Require the same answer IDs, hold reasons and explicit exit confirmation.
3. **Evaluate narrower invitations.** Compare current shared codes with single-use invitations for teams that add guests mid-session. Keep current roster visibility and test simultaneous joins before expanding access.

These are candidates for future work. The [operations guide](operations.md) describes what ships now.
