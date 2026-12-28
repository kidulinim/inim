# ADR-028: No terminal of INIM's own; ssh through the pipe

**Status: accepted (2026-12-28)** with spec v0.13 §6.14. The draft of 2026-12-22 (an
independent expert) proposed a remote command and a terminal of INIM's own on
devices marked "mine", as Phase 9c, and left open whether it is needed at all
once ssh runs through `inim pipe`. Decided by L1: it is not.

## Question

How does somebody work on another computer of theirs, or on a contact's who allows
it, person or agent?

## Decision

1. **ssh through `inim pipe`.** The host offers its ssh server as a `tcp` service to
   one contact (ADR-027); `inim ssh` starts the system's ssh over it with safe
   settings (spec §6.14). Terminal, single commands, `scp`, `sftp`, `rsync` and `git`
   come with it.
2. **Two locks.** The npub's right opens the way; the ssh server decides who logs in
   and what they may do.
3. **The host key travels in the list of services**, inside MLS, so the first
   connection needs no question and no agent has to switch the check off. ssh gets
   it by `KnownHostsCommand` with `StrictHostKeyChecking=yes` (OpenSSH 8.5 and later).
   Tried on 2026-12-28 with OpenSSH 9.6 through a pipe: the right key passes
   without a question, another key or none ends the connection.
4. **ssh runs without the user's configuration** (`-F none`) and with a login name that
   was given. `IdentitiesOnly` does not take back an `IdentityFile` from the
   configuration: with a `Host *` there the host sees the key for a code-hosting site
   too, by which a person can be found. Without a name ssh sends that of the guest's
   account. (Both tried with OpenSSH 9.6 by the draft's author.)
5. **Agents too**, with `services.open` for that service and an ssh key of their own.
6. INIM writes no terminal, no remote command and no screen sharing.

## Alternatives

| Alternative | Why not |
|---|---|
| A terminal of INIM's own (the draft) | The most dangerous function there is, to be written and watched on Linux, macOS and Windows (pseudo-terminals, sizes, signals, sessions, logs), for people who have a computer without an ssh server; Windows 10, 11, macOS and every Linux have one to switch on. In `inimd` it would run beside the keys |
| The same as a separate program behind `inim serve` | Possible for anybody today without INIM's help; if it is ever wanted, this is the place, not `inimd` |
| A terminal for contacts marked "mine" only | The mark would grant something; now it grants nothing (§6.13) |

## Consequences

- Stream types 3 and 4 of the draft are not assigned.
- On Android nothing is hosted; as a guest the phone can use an ssh program with
  `inim forward`.
- Whoever has no ssh server is told how to switch it on, by `inim service suggest`.
