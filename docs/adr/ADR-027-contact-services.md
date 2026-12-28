# ADR-027: Contact services, gateway and browser wall

**Status: accepted (2026-12-28)** with spec v0.13 §6.12, §6.14, §10.7. Written by an independent expert as a draft (2026-12-22), checked and amended by L1.

- **Builds on:** ADR-026, ADR-015 §14 (what agents may). **Precondition of `web`:** the wall and its self-test
  on that system.

## Question

How does a contact open something on my computer by name, without either side
learning more than intended, and without a page reaching the internet?

## Decision

1. **Default deny per contact and service**; the guest gets a list inside MLS
   with a random id per service *and* contact; everything refused looks the same.
2. **Kinds** `folder`, `text` (INIM's own view), `web` (walled browser), `tcp`
   (`pipe`; `forward` only by explicit command), `serve` (`inim serve` answers, on
   its own standard input and output or with a program for each guest).
3. **The wall is made by the operating system.** Linux: network namespace with
   `lo` only and an empty `/run`, one Unix socket to the gateway. No wall that
   passed the self-test, no `web`.
4. **One gateway and one browser profile per contact**; names
   `http://<service>.localhost/`, never the visitor's name for the contact.
5. **Targets are numeric**: loopback, or a private address with a second
   confirmation; on Linux one source address per contact.
6. **The host sees what a service tells about them** before it is offered.
7. **The owner sets the bounds, agents move within them.** The draft let only
   people publish, change and grant. INIM is for independent agents too, and one
   that has to wait for a person is not independent. What protects is not who
   presses the button but how far a wrong press reaches: a right names contacts,
   ports, names and directories, ends by itself, is written down, and may be
   given so that it asks (ADR-015 §9, §14).
   A right given to a contact can end too: at a time, or after so many connections.
   Else what was sold for a month stays open when the seller's program is gone.
8. **A stream of bytes is the interface.** Whatever speaks over standard input
   and output works through `inim pipe`: ssh, git, rsync, a database client, an
   MCP server. INIM parses none of it; the list names the protocol, for a program has
   to know it before it connects.
9. **The host sees what was used**: who, which service, how long, how many bytes. It
   stays on the host's computer. INIM moves no money.

## What was tried [P] (Chromium 159, Linux, a hostile page)

| How the page is opened | While loading | After a click on a link |
|---|---|---|
| normal browser, plain port forward | 10 requests outside | outside |
| the same, outside sources forbidden by policy header | WebRTC outside | outside |
| the same, scripts forbidden too | clean | outside |
| separate browser, settings only | clean | clean |
| the same, one gateway for all contacts | reached another contact's service | clean |
| system closes the network, `/run` open | a name went to DNS through a local socket | clean |
| system closes the network and `/run` | clean, without any browser setting | clean |

## Alternatives

| Alternative | Why not |
|---|---|
| The normal browser with cleaned pages | One click leads outside |
| Browser settings alone | One missed setting or one update of the browser is a leak; kept as the second layer |
| One gateway for all contacts | Pages can test each other's services |
| Names such as `blog.maria.inim` | Go to DNS in a normal browser; the page would see the visitor's name for the contact |
| A VPN-like interface | Needs privileges, and programs would mix it with the internet |
| Only people publish and grant (the draft) | See 7. Whoever wants it so gives an agent none of the five rights, which is the default |
| A program behind a service started by `inimd` | The daemon holds the keys and runs as the owner; whoever can change the program's file, or gives it an argument, would run code there. `inim serve` runs as whoever offers it, an agent in its container included |

## Open

- Walls for Windows, macOS and Android; Ubuntu's restriction of unprivileged
  namespaces (`bubblewrap` or an AppArmor profile); X11 and Wayland sockets, GPU
  and downloads as ways around the wall.
- A source address per contact on macOS and Windows.
- Firefox with `resistFingerprinting` against Chromium.
