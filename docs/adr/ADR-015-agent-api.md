# ADR-015: Agent API — who an agent is, what it may do, approvals, MCP

**Status: accepted** (Phase 6 author, 2026-12-24; first and second expert,
2026-12-25, with corrections that are worked in): the access model (§1 … §8),
implemented by patch P6.1, and the event rows of §10. §11 is implemented by
patch P6.2a, §10 by P6.2b, §9 by P6.3a, each amended with its patch
(2026-12-25), and an agent's own conversations (§4) by P6.3b, by the rule of
both experts (2026-12-27). §12 is implemented by patch P6.4 (2026-12-28), which
also brought the limits by size (§7). §13 is implemented by patch P6.5
(2026-12-28), §15 came with P6.6 (2026-12-29), §16 and the right
`transit.configure` (§4) with P6.7 (2026-12-29).

- **Spec:** v0.12 §3, §9.1, §9.3, §10.2 … §10.5, §11, §14.2, §14.3, §15.1,
  §15.3.
- **Builds on:** [p2-core-skeleton](../plans/p2-core-skeleton.md) §6 (owner,
  socket, token), [p4-node-host](../plans/p4-node-host.md) (the methods and
  events of the node), [ADR-005](ADR-005-card-invitation-enrollment.md),
  [ADR-007](ADR-007-storage-provider.md),
  [ADR-024](ADR-024-discovery-by-npub.md).
- **Patches and criteria:** [p6-plan.md](../plans/p6-plan.md),
  [p6-test-matrix.md](../plans/p6-test-matrix.md).

## Question

`inimd` knows one client, the owner: whoever reads `<profile>/ipc.token` may
do everything, up to exporting the `nsec`. The specification wants programs
and AI agents to run the messenger unattended, with rights of their own,
approvals, an audit and MCP. Who is an agent, what do its rights protect
against, and what do they not?

*Capability*: one of the names of spec §10.3 (`read`, `send`, …). *Right*: a
capability given to one agent, for a conversation or for all, until a time.

## Facts

Measured or read on 2026-12-24, INIM at `a624338`; 10 … 12 on 2026-12-25.

1. **The owner token is a file of the owner's user** (0600, new at every
   start). Every program of that user can read it. An agent's own shell
   sandbox does not change that: the Bash sandbox of Claude Code "isn't a
   security boundary" by its documentation, file tools, hooks and MCP servers
   run outside it, and for limits on the program itself it names a container
   or a virtual machine
   ([sandboxing](https://code.claude.com/docs/en/sandboxing),
   [environments](https://code.claude.com/docs/en/sandbox-environments)).
2. **`SO_PEERCRED` shows the uid the peer has on the host** (Linux 6.18;
   user namespace mapped or not, pid namespace). A rootless container whose
   root is the owner's user passes `inimd`'s test, a container with a uid of
   its own does not: the uid does not tell an agent from the owner.
3. **Linux honours the mode of a socket file:** 0600 keeps other users out,
   0660 lets the group in. A socket *file* mounted into a container is dead
   after `inimd` restarts (`ECONNREFUSED`, the file is made anew); a mounted
   *directory* goes on working.
4. **After a contact was removed and added again there are two 1:1
   conversations** with that npub. `send_message` and `messages.list` by npub
   then answer `ambiguous_conversation`, at both ends, for the owner too. The
   former conversation still carries texts both ways if both devices kept it.
   `group_before` (migration `0010`) tells the two apart. (As it was before
   P6.1. Since Phase 5 patch 2b the node keeps which group is a contact's
   conversation, and nothing leaves in the former one any more.)
5. **A refusal tells something.** `messages.list` of a stranger answers
   `no_conversation`, `search.start` for a contact `already_contact`, for a
   blocked npub `blocked`.
6. **Two equal texts within one second become one message:** the second
   `send_message` returns the first one's id, the contact has one. The id is
   the hash of time, author, kind, tags and text. With a random tag in the
   event both arrive; the same event handed over five times is still one
   message at both ends.
7. **An event can be lost.** The node stores a received message, then puts
   its event into memory; `inimd` killed in between has the message after its
   restart and never reports it. (As it was before P6.2b.)
8. **MCP 2026-07-28** has no `initialize`, no sessions and no requests from
   the server; every request carries its version
   ([versioning](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning)).
   New error codes are to lie outside −32768 … −32000; −32020 … −32099 belong
   to MCP alone and −32002 must not be sent
   ([error codes](https://modelcontextprotocol.io/specification/2026-07-28/basic#error-codes)).
   INIM's `locked` is −32002, `access_revoked` −32020 (MCP: `HeaderMismatch`),
   `engine` −32021 (`MissingRequiredClientCapability`).
9. **`rmcp` 3.17.0** (Apache-2.0, Rust 1.88;
   [tag](https://github.com/modelcontextprotocol/rust-sdk/tree/rmcp-v3.17.0),
   commit `e447c074`) with only `server` and `transport-io` adds 26 packages
   to `Cargo.lock` and changes none; no HTTP, TLS or socket crate is among
   them. A trial server builds on Rust 1.90, answers `server/discover` and
   calls without `initialize`, and serves clients that still send
   `initialize` with no extra code. An error number of ours goes out
   unchanged if it is handed to `rmcp` as an error. (P6.5 takes 3.17.1: the
   same 26 packages.)
10. **A directory is as safe as what lies above it.** With the directory
    itself right (own, 0750) but its parent writable for a group, a user of
    that group renamed it, put one of his own in its place and got the `hello`
    of an agent, token and all (found by the first expert).
11. **`/proc` shows a process to every program of its user**, unless that
    program has a process space of its own: with the profile directory hidden
    from it, one read the owner token through `/proc/<pid>/root` and opened
    `/proc/<pid>/mem` (found by the first expert). With the process's
    "dumpable" flag off neither works, nor `environ` and `maps`; the token
    file is still seen through any other process of the owner.
12. **Events lost the id of what they are about.** The log wrote the number of
    the event over the field `id`, so nobody learnt which invitation or search
    was meant (read: `node_host.rs`, since Phase 4 patch 5b).
13. **A call without an answer says nothing.** `inimd` was killed 24 times
    while it sent a text; 12 calls had no answer, and some of these texts were
    stored, some not. A program that sends such a text again had one of them
    there twice, at both ends; the others only fell into the same second
    (fact 6). MDK's own connector writes a key down when the text is sent, so
    a crash before that sends it twice
    ([send_idempotency.rs](https://github.com/marmot-protocol/mdk/blob/v0.23.0/crates/agent-connector/src/send_idempotency.rs)).
14. **A description that nothing checks is wrong** (2026-12-28). The first
    table of all answers was written by reading the code. Held against every
    answer in the tests it had five mistakes: a field of another type, the
    length of an id in two places, an error left out, a field no answer has.
15. **How others describe and freeze an API** (read 2026-12-28).
    [OpenRPC](https://spec.open-rpc.org) describes JSON-RPC methods; its
    schemas are JSON Schema Draft 7, its tools check documents up to 1.3.2.
    Go keeps a file with a line for each promise of a version, to which lines
    are only added ([api/README](https://github.com/golang/go/blob/master/api/README)).
    Lists that are not given in pages from the start cannot be later without
    breaking who reads them ([AIP-158](https://google.aip.dev/158)). Beyond
    2^53 − 1 a JSON number is not safe with every reader
    ([RFC 7493](https://www.rfc-editor.org/rfc/rfc7493) §2.2).
16. **What programs do with the tools of a server** (read 2026-12-28).
    Claude Code shows its model `structuredContent` of a result and `content`
    of an error, puts more than 50 000 characters into a file of which the
    model sees the beginning, and cuts descriptions at 2048 characters
    ([MCP in Claude Code](https://code.claude.com/docs/en/mcp)). Codex cuts a
    result of more than 40 000 bytes out *in the middle*, keeps 1000 bytes of a
    description, takes a hint that is missing for the worst case, runs what
    only reads without asking and side by side, and gives a call up after 60 s
    ([outflank](https://outflank.nl/blog/2026/09/30/mcp-design),
    [Codex](https://learn.chatgpt.com/docs/extend/mcp)). Others show `content`
    alone. All of them allow and forbid tools by name.
17. **A model reads what no person sees.** Tag characters (U+E0000 … U+E007F)
    are letters to it and nothing to the reader, and texts with orders in them
    get past people ([arXiv 2607.05744](https://arxiv.org/abs/2607.05744)).
    INIM's names and notes cannot hold them (ADR-005); the text of a message
    can. `inim` showed them as nothing, also in a text that waits for a yes.
18. **MCP can wake an agent, in some programs.** The extension
    [Events](https://modelcontextprotocol.io/extensions/events/overview)
    (SEP-3415, final; the extension is in beta) has a client subscribe to what
    happens at a server, with cursors, and without the model. In December 2026
    Claude Code has it behind a switch, and OpenCode and Docker Agent have it
    ([who has what](https://modelcontextprotocol.io/extensions/client-matrix)).

## Decision

### 1. Who is an agent

**An agent is a program with a token of its own.** A script, a bot, the MCP
server of an AI model: `inimd` does not ask which. Whoever holds the owner
token is the owner. An agent never gets the owner token, whatever the mode,
and INIM's own programs for agents (`inim agent`, `inim-mcp`) refuse it.

What the rights are for:

| | Threat | Rights help |
|---|---|---|
| T1 | a program that errs: the wrong conversation, a loop that sends | yes |
| T2 | a model that follows an instruction in a stranger's text, with INIM's tools only | yes: it can do what its token allows and nothing else |
| T3 | the same model with a shell or file tools as the owner's user | **no**: it reads `ipc.token`, runs `inim`, or reads the key file. It needs one of the ways B … E below |
| T4 | malicious software of the owner's user, or root | no; out of scope (§14.3) |

**Two modes** (spec §10.3). *Owner mode*: the agent has a profile of its own,
with its own npub, under its own user; nothing of a person is within its
reach. Whoever sets it up makes the profile and the token once; from then on
it runs alone. It uses a token all the same, because its texts come from
strangers.
*Delegate mode*: the agent works on a person's profile with a few rights.

### 2. How an agent connects

| Way | T1, T2 | T3 | For |
|---|---|---|---|
| **A** the owner's user, `<profile>/inimd.sock`, agent token | yes | no | scripts; programs without shell and file tools |
| **B** the owner's user, but the *whole* agent program in a sandbox that does not show it the profile directory **and has a process space of its own with its own `/proc`** (fact 11); agent socket | yes | as good as the sandbox | desktop agents |
| **C** another user of the machine; agent socket with a group | yes | yes | services |
| **D** a container that sees the directory of the agent socket and nothing else of INIM | yes | as good as the container | agents with a shell |
| **E** owner mode under a user of its own | yes | there is nothing of a person's to take | bots with a name of their own |

The guide (P6.4) says this in the same words and recommends C, D or E for
every agent with a shell.

**The agent socket** is new: `inimd --agent-socket PATH`, off by default.

- It takes agent tokens only. The owner token is refused there, also the
  right one: a copy of it is worth nothing in a container.
- The peer's uid is not checked (fact 2); the log names it at level `debug`.
  (Above that level nothing is logged of a connection there: whoever may
  connect could fill the disk with it. Refused tokens are in the audit log.)
  Who may connect is decided by the file system: the socket is 0600; with the
  option `--agent-socket-group GROUP` it belongs to that group and is 0660.
- Its directory is what one shares or mounts (fact 3). The path is absolute,
  without links; the directory exists, belongs to the daemon's user, and
  nobody else writes to it. **Everything above it, up to the root, belongs to
  that user or to root, and nobody else writes there either** (fact 10), but
  for a directory with the sticky bit, as `/tmp` is. It neither lies in the
  profile directory nor holds it: whoever is shown the one would be shown the
  other. Otherwise `inimd` does not start and makes nothing: whoever has a
  hand in the path could put a socket of his own in its place and collect
  tokens.
- Something else at the path is never deleted: only a socket that nobody
  answers on is replaced.

The owner's socket stays as it is: same uid only, closed without a byte
otherwise. It takes agent tokens as well (way A).

**`inimd` closes its memory**: before it reads anything secret it turns its
"dumpable" flag off (`prctl`). No other program of its user reads its memory
or its files through `/proc/<its pid>` any more, and a crash leaves no keys on
the disk. That is one way less, not a wall: way B needs what its row says.

No TCP, also not on loopback, and no abstract socket: neither has a file mode.

### 3. Tokens

`inim-agent-v1.<id>.<secret>`: 8 and 32 random bytes in hex. The prefix lets
secret scanners find it.

- The database holds the id, the name, SHA-256 over a domain string, the id
  and the secret, the times and the limit; not the secret. 256 random bits
  need no slow hash. The comparison takes constant time.
- The token is shown once, when it is made; `inim agents create` with
  `--token-file FILE` writes it to a new file (0600) instead, which it makes
  first: no token without a place.
- Every token ends: after 90 days by default, 366 at most; the owner renews
  it with `agents.renew`. At most 64 tokens live at a time.
- A wrong, unknown, ended or revoked token gets the same answer
  (`unauthorized`), and the connection is closed.
- Only the owner makes, changes and revokes tokens and rights. No capability
  includes that, `admin` neither.

### 4. Capabilities and rights

A new token may do nothing. Each right has its own number and its own end and
is revoked by itself. No capability includes another.

| Capability | For | Methods | Events |
|---|---|---|---|
| (none) | — | `hello`, `describe`, `info` (short), `wait_events` (filtered); `approvals.list`, `approvals.state`, `approvals.withdraw` for its own calls (§9) | `node.started`, `node.stopped`, `node.failed` (no detail), `resync`; `approval.resolved` for its own calls; `enrollment.met` for what it began itself (*own*, below) |
| `read` | a conversation; its *own* (below); or all, those to come as well | `messages.list`, `messages.get`; `contacts.list` cut to it | `message`, `message.invalidated`, `message.restored`, `group.*`; since P6.7 `message.queued` of texts it did not write itself, `message.withdrawn` |
| `send` | a conversation; its *own*; or all, those to come as well | `send_message`; `messages.withdraw`, `messages.send_again` for its own | `message.delivery`, `message.not_delivered` |
| `contacts.manage` | — | `contacts.*`, `blocklist.*`, `enrollment.sas`; `invite.list`, `search.list` in full | `contact.added`, `enrollment.established`, `enrollment.failed`, `revocation.changed`, `search.changed`, `profile.updated`, `welcome.failed`, `welcome.unusable` |
| `invite.create` | — | `invite.create`, and `invite.list`, `invite.state`, `invite.revoke` for its own | `invitation.expired`, `enrollment.*` for its own |
| `invite.accept` | — | `invite.preview`, `invite.accept`, `enrollment.state` for its own | `enrollment.*` for its own |
| `search` (new, ADR-024) | — | `search.start`, and `search.list`, `search.now`, `search.withdraw` for its own | `search.changed` for its own; `enrollment.established`, `enrollment.failed` of whom it found |
| `approvals.resolve` | — | `approvals.resolve`, and `approvals.list`, `approvals.state` for all but exports and transit; `requests.*`, `offers.list`, `offers.accept`, `offers.refuse` | `approval.required`, `approval.resolved`, but not of exports and transit; `enrollment.request`, `link.requests`, `box.requests`, `offer.*` |
| `admin` | — | `lock`, `link.*`, `box.reading`, `offers.policy`, `list_audit_log` | `link.expired`, `lane.migrated`, `peer.key_mismatch`, `credential.rotated`, `bootstrap.expired`, `rotation.overdue`, `card.updated`, `op.failed`; `enrollment.established`, `enrollment.failed` of who came by a link of its own |
| `identity.export` | — | `export_identity`, each time after the owner's yes (§9) | — |
| `transit.configure` (P6.7) | — | `transit.get`, cut; `transit.set`, after the owner's yes unless the owner has said otherwise (below) | — |
| owner only | — | `initialize`, `unlock`, `generate_identity`, `import_identity`, `get_own_profile`, `shutdown`, `agents.*`, `box.screen`, `box.npub_copied`; since P5.5 `messages.read`, `receipts.policy`, the fields `read` and `unread` (what the user has read is no business of a program), and `again` of `invite.accept` and `search.start` | everything else |
| not yet | — | `group.manage` (Phase 8): refused when a token is made | — |

- **A right names a conversation, not a person.** Given an npub, the owner's
  command takes the contact's present 1:1 conversation; the npub is kept for
  display. A contact that was removed and added again is a new acquaintance,
  perhaps somebody who stole its `nsec` (ADR-005, patch D10, note 5): a new
  conversation, so no right passes over, and the owner decides anew.
- **What an npub names**, for a right, for an agent and for the owner: the
  conversation the node keeps for that contact, the group its enrollment made
  (`Node::conversation_with`, Phase 5 patch 2b). None in the moment between
  the yes and the new one, nor when others were invited into it:
  `no_conversation`. A larger group that has come down to the two is a group
  like any other and has its id. Somebody met in a group was never added: then
  it is the only group of just the two, and with several
  `ambiguous_conversation`, and no right is given.
- **`read` opens the whole conversation**, also what was written before the
  right was given.
- **Its *own* conversations** *(P6.3b; the rule is the first expert's, what it
  takes the second's, 2026-12-27)* are those that agent alone has brought about:
  with whoever used its invitation or its public link, whom it asked by an
  invitation of theirs, whom it looked for, **if meanwhile no other way to that
  person was open, neither the owner's nor another agent's**. So an agent can
  meet people and talk with them, and has no part in what the owner talks with
  others. All others are the owner's, who may give a right for one of them as
  for any. Another way is
  - a request of theirs at somebody else's invitation or link, one that asks to
    be added again too;
  - a request of theirs in the box: whoever looks for the npub looks for the
    owner. So when the agent and a person look for each other at the same time
    the conversation is the owner's, and an agent that has rights for its own
    alone does not see it until the owner gives it one. Only if they have
    answered the agent before their request is out of the box here, nobody here
    knows that they looked;
  - an invitation of theirs, or a search for them, that somebody else here has
    used or begun.

  Who says yes makes no difference: to let in is not to ask. Whom the owner lets
  in at the agent's invitation is the agent's; whom the agent lets in with
  `approvals.resolve` at the owner's link came to talk with the owner.
- **Why so strict.** Somebody waits for the owner; a text asks the agent to look
  for an npub (T2); looking for a person who waits is the yes (below), and with
  whoever asked for the owner the agent would talk. What was read stays read,
  and a right the owner can give with one command.
- **It is written down as it happens** (`agent_asked`), for afterwards nobody
  can tell. The node lets in at once whoever waits when they are asked for, and
  a search that found them so leaves no trace. Of two enrollments that cross,
  one is rolled back and reads `failed`, as if it had long been over; which of
  the two, the npubs decide. What is left it forgets when the two have met. So
  each thing an agent begins with a person has a row that says whether it is its
  alone: looked at before the agent or the owner asks for somebody, and after
  the steps of the node. The row stays when the search is found or the
  invitation used, for then there is only the contact, and goes when the
  conversation is there and it is written down whose, or when nothing has come
  of it. **What is not written down is the owner's**: a conversation from
  before, a crash at the wrong moment, a case nobody has thought of. It is
  decided once, before anything of the conversation is shown; `agents.list`
  shows which are whose (`own`).
- **The agent hears of it.** When the person it asked for, or who came by its
  invitation, is a contact and the conversation not its own, the event
  `enrollment.met` says so (`npub`, and `invitation_id` as it knows it): what it
  began is over, and it need not wait. `enrollment.established` has `own` for an
  agent, and so has `enrollment.state` or a search that is over; `search.start`
  answers `own: false` when the person had waited for somebody else.
- **A contact of the owner's stays the owner's until the owner removes it.** Who
  has lost us and comes back by the agent's link is still that contact, and the
  conversation that follows the owner's is the owner's too. If an agent removes
  a contact, that does not count: with `contacts.manage` it could make every
  contact its own. Whom the owner has removed is a stranger, and the agent may
  meet them anew.
- **The yes to a contact that asks to be added again is the owner's alone**
  (both experts, 2026-12-27): `requests.accept` and `approvals.resolve` of an
  agent are refused, `needs` `owner`. It closes the conversation there is, ends
  the access of the device they had, and says that whoever asks is still that
  person, whose key may have been stolen (ADR-005, patch D10, note 5). A no is
  no such thing; but one that blocks takes `contacts.manage`, for it ends the
  contact. Phase 5 patch 5 will let the owner use a new invitation of a contact
  that has removed us: that consent is not an agent's either.
- **Nothing is written into a former conversation**, by nobody: the node
  refuses it (`conversation_closed`), and what waited there has failed. An
  agent that may send to all hears the same (until P6.4 it was
  `former_conversation`); one whose right was for that conversation is refused
  as anywhere outside its rights. `read` stays: what was given to read was
  read.
- **`contacts.list` tells them apart:** `conversation` is the one the npub
  names, or `null`; `former` are those from before, which are only read;
  `conversations` are all groups of just the two. An agent without
  `contacts.manage` sees of all three what it may read. One that may read a
  former one alone sees that it is one, and not that there is another.
- **`approvals.resolve` is for a supervisor.** It reads the names and notes of
  strangers and lets them in. An agent that talks with people should not have
  it, or a note that asks for it opens the door.
- `group.change` names no group while one is being founded: then it is the
  owner's alone.
- **What INIM's nodes write each other** (kind 30078: profiles, new addresses,
  keys, the empty message in place of a withdrawn one) no agent gets, neither
  as an event nor in `messages.list`. There is nothing in it to read, and
  number and time would tell about the profile. The owner may leave it out too
  (`service: false`).
- **Its own** invitations, requests, searches and texts are those this token
  made; `inimd` writes down who made which. To an agent with `read` another's
  text is there to read, not to take back; asked for that, `inimd` answers as
  if there were none. Without `contacts.manage` an agent learns
  nothing of the others: a list of invitations is a list of acquaintances. Nor
  does it take one over: where the node would answer with another's request on
  the same invitation, or end another's search for the same person, the agent
  is refused (`enrollment_pending`, `search_open`). A public link can be asked
  again when a request to it has ended; the request is then whose it was last.
- **`auto_accept` in `invite.create` is refused to an agent** until the owner
  allows it for the profile (`agents.policy`, off at first; P6.3b, spec §10.5).
  With a right that asks the call waits as any other, and who decides sees it.
  Turned off, it is refused again, also to a call that has waited; invitations
  that are out stay what they are and can be revoked.
- **`invite.accept` and `search` show the profile's npub and address to a
  person the agent picks**, for instance the writer of a text that asks for
  it; and their refusals show whether *one* npub is a contact or blocked
  (fact 5). Whoever gives them gives that away, ten times an hour (§7), or
  gives them so that they ask (§9).
- **They also let in.** If that person waits for a decision already, looking
  for them or using their invitation is the yes, at once and without
  `approvals.resolve`; so it is for the owner. `agents create` says it. The
  conversation is the owner's then (*own*, above).

- **A switch of transit shows whose router it is** *(P6.7; the rule is the first
  expert's and stricter than the one proposed, the owner agreed, 2026-12-29)*.
  Every router says in its public record whether it relays. Whoever talks a
  program into switching it, and looks at the records of all routers meanwhile,
  knows after a few times which one is this person's, and its address. A sentence
  in a text can do that (T2), and what a program reads besides INIM nobody here
  knows. So
  - a right that is given without a word on it **asks**, whatever else the token
    may do. Without a question it is given only by an option of its own
    (`--transit-without-asking`, in the API `ask: false`);
  - and never to a token that is shown words others chose, whichever right comes
    first (`transit_has_to_ask`). That is not only texts: with `contacts.manage`
    come the names contacts give themselves, with `invite.accept` the one in an
    invitation, and a request fits into a name (the second expert). No list says
    which rights these are but the tables of §12, by the mark `untrusted` in an
    answer or an event. Today they are `read`, `contacts.manage`, `invite.accept`
    and `approvals.resolve`; one that is made some day is judged in the same way;
  - **the owner alone decides** about such a call and knows of it, as of an
    export: an agent with `approvals.resolve` reads what strangers write too.
    `inim approvals` says what a yes gives away, because the one who had the
    program ask may be the one who asks the owner to say it;
  - without a question all agents together change it **four times within a day**;
    more waits for a yes. A script that stops relaying for the night needs two.
    The count lies in the profile, so no restart and no flood of other calls
    makes it forget;
  - an agent is told what was set and whether the router has it so (`enabled`,
    `share_percent`, `max_tunnels`, `applied`), and **no number of the router's**:
    somebody who builds fifty tunnels through a router could ask the program how
    many there are now. That a router is a hidden one it learns only when it asks
    it to relay, for that is refused;
  - a call that changes nothing is answered at once. Nobody is asked, nothing is
    counted, and the router is not told;
  - `inim-mcp` has no tool for it.

### 5. What is checked, and where

1. Every method has its capability in the method table; without an entry it is
   the owner's. A method nobody thought of is closed to agents.
2. The scope is checked **on the node's thread, after the conversation has
   been found and before anything is done**, in the same job: nothing can
   change between the check and the action.
3. **A refusal does not tell.** For a conversation outside the scope, a
   stranger and an id that does not exist an agent gets the same answer,
   `permission_denied` with the capability it lacks.
4. Answers are cut to the scope: `contacts.list` shows the contacts of the
   agent's conversations and of their conversations only those; `info` shows
   the API version, the state, the own npub and the agent's own rights, and
   no path, socket, counter or other agent.
5. Events are filtered when they are handed out, by type and conversation. A
   type the filter does not know is hidden. `next` passes over hidden events,
   and a waiting call goes on waiting. From the gaps in the numbers an agent
   sees how many events were hidden, not which.
6. Rights are read anew at every call and every event. When a token is
   revoked its connections are closed, a waiting `wait_events` included; a
   call that had passed the check is finished.

### 6. Locked profile, idle lock

Tokens and rights lie in the profile's database (§9.1), which is closed while
the profile is locked. Then every well-formed agent token, good or not, gets
`locked` with `retry_after_s`, and the connection is closed. A connection
opened before stays; its calls answer `locked`, and after the unlock its
token is checked again. An agent never unlocks.

**No call of an agent counts as activity, and none holds the idle lock off.**
Otherwise a program that asks every ten seconds would keep a person's profile
open for good. An unattended agent uses a profile with a key file (§9.3),
which does not lock by itself.

### 7. Limits

| Limit | Value |
|---|---|
| connections of all agents, of one token | 32, 8; apart from the owner's 32 |
| time until `hello`, on both sockets | 10 s |
| calls of a token | 600 a minute, 100 at once |
| time of a token on the node's thread and with the event log | 15 s a minute, 5 s at once |
| texts of a token, over all conversations | 20 a minute; the owner sets 1 … 600; as many taken back, counted apart (P6.2a); one that is sent again counts as one more (P6.4) |
| bytes of these texts (P6.4) | 1 MiB at once, that is four of the longest; then 2 KiB a minute for each text a minute: 40 KiB with 20, 57 MiB a day |
| texts that wait for a yes (P6.4) | 1 MiB of a token, 4 MiB of all (`approvals_full`) |
| one answer (P6.4) | a line of 1 MiB; a page of a list: 1000 rows and 512 KiB, of messages: 200 and 256 KiB of them, or a single one that is longer |
| people a token approaches: `invite.accept` and `search.start` together | 10 an hour |
| open invitations of all agents together | 6 of the node's 8 |
| open searches of all agents together | 24 of the node's 32 |
| transit changed by all agents together without a question (P6.7) | 4 times in 24 hours; more waits for a yes (§4) |

Over a limit: `rate_limited` with `retry_after_s`; over a share: `refused`,
`invitations_full` or `searches_full`, as from the node. The counts live in
memory and outlast a lock. The owner has no limits, and what the shares leave
is the owner's. Spec §10.5 asks for outgoing limits by default; the node's
time is there because a call may be a long one and everybody waits for that
thread; since P6.4 none reads more than a page of a conversation. A person is counted before anything is answered, since
a refusal says something about that person too. A call that is made again with
the key of the first one (§11) sends nothing and is not counted as a text.

### 8. Audit and error codes

**Audit.** `audit_log` gets agents as actors (`agent:<id>`).

- Every changing call of an agent, every refusal for want of a right or
  because a share is used up, every `hello` refused to a token that is known;
  of the owner: tokens and rights, invitations, requests, links, searches,
  blocking, removing, offers, the reading of the box.
- **The row of an agent's call is written before the action** (`failed`,
  `interrupted`) and completed after it. If it cannot be written the call is
  refused and nothing happens. So no action is without a row, whatever
  crashes.
- Ids of conversations, invitations, requests and messages, sizes, counts,
  error codes. No texts, names, notes, URIs, tokens. An npub is its first
  eight hex digits; of a rejected request only the id stays, because
  rejecting leaves nothing (AC-T-30).
- Equal refusals within a minute become one row with a count. An agent's rows
  are the last 10 000 of that token; they push out no row of anybody else.
- When a text is asked for again (§11) the first repetition gets a row
  (`repeated`): that of the call before may say no more than `interrupted`. The
  others get none: they change nothing, and with 600 of them a minute an agent
  could push out its own rows. Never the key. The owner's own texts leave no
  row.
- A call that waits for a yes (§9) leaves a row with its number (`waits`); the
  decision is a row of who decided; when the call runs, it has a row of its
  agent's as ever, with that number (`approval`).

**Error codes.** The stable code stays the name in `error.data.code`. The
numbers of INIM's own codes move by 1000, to −31000 … (`locked` −31002,
`access_revoked` −31020), out of the range JSON-RPC and MCP keep for
themselves (fact 8); the five standard numbers stay. New: `permission_denied`,
with `needs`, `idempotency_conflict` (P6.2a), and `approval_required` with
`approval` (P6.3a), and `unavailable` with `reason`, which only `inim agent`
says (§12). `API_VERSION` stays 1: nothing is released, and P6.4 freezes what 1
means. A conversation from before a contact was added again is
`conversation_closed` to everybody, as the node has it (owner decision
2026-12-28); until P6.4 an agent heard `former_conversation`.

### 9. Approvals (P6.3)

*Amended 2026-12-25, with patch P6.3a: what a right that asks lets through,
what is kept of a call, a crash in the middle of a yes, who hears of an
export.*

Two kinds of decision wait for somebody, and each lives in one place:

- **What others ask of the profile**: contact requests and transport offers.
  They are the node's and stay there. `approvals.list` shows them beside the
  rest, `approvals.resolve` calls the same functions as `requests.*` and
  `offers.*`. There is no second store, and a request that is refused leaves
  no trace here either (AC-T-30).
- **What an agent asks for and may not do alone**: the table `approvals` keeps
  the call itself.

**A right is given in one of two forms: outright, or so that it asks.** With
the second everything that only reads goes on at once, and whatever changes
something waits for a yes. Without one go all the same: what takes back the
agent's own (`messages.withdraw`, `invite.revoke`, `search.withdraw`), looking
once more for whom it looks already (`search.now`), and `lock`. It is one rule
for all capabilities, so that whoever gives the right knows what it means.
`read` changes nothing and has no such form, nor has `approvals.resolve`:
nobody asks who may decide. Both forms can stand side by side, outright for
Bob and asking for all others.

**What waits is the call as it was found when the agent asked**, with the id of
the conversation and not with an npub that may name another one tomorrow. What
is shown to who decides is what will run. The agent gets `needs_approval` and
the approval's id (`call:17`); whoever may decide gets the event
`approval.required`. The same call again asks nobody twice: a text is known by
its key, any other call by its parameters, as long as it waits.

**After a yes that very call runs, once, under the agent's name**, if its token
and right still stand and the shares of §7 have room. The agent finds the
outcome in the event `approval.resolved` and in `approvals.state`. Of an answer
only ids are kept; the link of an invitation is in `invite.state` as long as
somebody can use it.

**When `inimd` dies in the middle of a yes.** The yes is written down before
the call runs, and what became of it afterwards, in one transaction with the
event. What the next start finds in between is brought to its end: a text goes
by its key, once and only once (§11), also when the agent gave none. Whether
any other call was made nobody can say; it is not made again, and its state is
`unsure`: to look at the lists is less trouble than a second invitation or a
second search for the same person.

**Who decides:** the owner, and an agent with `approvals.resolve`; no agent
about its own calls, also not with that right.

**An export** (`identity.export`) is given only so that it asks, and the owner
alone decides about it and knows of it. Its result is a secret and is stored
nowhere: the call answers the error `approval_required`, and after the yes the
agent's next export within ten minutes goes through, once. A switch of transit
(§4) is the owner's to decide and to know of in the same way; its call runs after
the yes like any other.

**Everything has an end.** What nobody decides ends after 7 days, and what
waits in vain at once, when the token or the right it needs has ended
(`expired`). With the end, whichever it is, the parameters go: a text that was
refused lies nowhere any more. What became of a call is known for 7 days.

**Limits.** 16 calls of an agent wait, and 64 of all together, and no more than
§7 says in bytes (`approvals_full`). Texts and people are counted when the agent asks (§7), and
not again when the call runs. Of an agent's calls that are over the last 256
are known. **No agent can make the list so long that nobody can read it:**
`approvals.list` shows 500 characters of a field and says so (`cut`), and has
the last 100 calls that are over; `approvals.state` shows the whole call. What
could not be sent for its length does not wait.

Of the actions §10.3 names, accepting a new npub and transport offers are of
the first kind, export is of the second, and adding members to a group joins
the second with Phase 8. The first kind has its own events; those that name
one request or offer carry its id for `approvals.resolve` (`approval`).

**An agent that is to work alone** (P6.3b) gets `read` and `send` for its *own*
conversations and the capabilities to invite, to accept and to look for
somebody (§4); the policy for strangers stays `ask` (spec §10.5) unless the
owner allows agents `auto_accept` for the profile.

### 10. Events over restarts (P6.2b; agreed with the second expert)

*Amended 2026-12-25, with the patch: where a program begins (`last`), what is
told while the profile is locked, `resync` after a step that failed as well.*

Events lie in the profile's database, with numbers that grow for the life of
the profile. A program keeps two things of its last answer, `run` and `next`,
and goes on with them whatever happened in between: a lock, a restart, a crash
of either side. **It hears of every event it may see, in order, and of none
twice.** (One that ends after it has handled an event and before it has kept
`next` hears of it again; the number tells.) `wait_events` keeps its form:
`run` is the id of the log instead of the process, `reset` says that the
cursor belongs to another log (or is a number this one never gave) and that
the answer starts at the beginning, `gap` that events after the cursor are
gone: 30 days are kept, and no more than 100 000 events.

**The event is written in the transaction of what it reports.** That is the
only way without a loss: written later, it falls into the gap of fact 7;
written before, it reports what may not be. The transactions are the node's,
so the second expert wrote the table and the rows (Phase 5 patch 2b, migration
`0014`):

- `inimd` hands the node a function that turns a `NodeEvent` into a row (type,
  conversation, JSON); the form of the events stays in `inimd`. It is pure: no
  database, no lock, no waiting. The node adds the time and the subject.
- For the events of messages (`Message`, `Delivery`, `MessageInvalidated`,
  `MessageRestored`, `NotDelivered`) in the same transaction as the row of the
  message or the delivery. For the others right after their state. After a
  crash the engine hands out again what it had: an event is written only with
  a row that is new, so none comes twice.
- The number of the row is the cursor and never given again; `inimd` writes
  its own events (`node.started`, `node.stopped`, `node.failed`, `resync`)
  into the same table and drops the old ones.
- `MessageInvalidated` and `MessageRestored` name their conversation and the
  message's `app_event_id`; `Message` comes no more for kind 30078.
- **A rejected request leaves no trace** (AC-T-30), not here either: the
  subject of an event names the request, and the node deletes its events in
  the transaction that rejects it. The subject is the id *and* the npub:
  several people may wait on one invitation, and rejecting one of them must
  not touch the others. Nor does its place show: `gap` tells of what was
  dropped for its age or number alone.
- **So it will be with a conversation that is deleted**, when that comes: the
  node takes its events along in the transaction that deletes the messages,
  and leaves one event that says so.

**What may have changed without an event** is what is told right after its
state, when something goes wrong between the two. Then `inimd` adds the event
`resync`: at the next start when it was not stopped but killed or crashed
(once, however many starts it takes until the node runs again); at once, no
more than one a minute, when a step of the node failed or an event could not
be written. It names nothing, so every agent gets it. `reset`, `gap` and
`resync` ask for the same: read the lists again. The first two are told at
once, also when there is no event to go with them.

**A text of this profile's own** that somebody here sent or took back has events
since P5.5: `message.queued` and `message.withdrawn`, which the node writes with
the text itself. The owner is told of all of them, and since P6.7 so is an agent
that may read the conversation, **but for the `message.queued` of its own texts**:
one that answers whatever is written there would answer itself for ever. Before
that no agent heard that the owner had answered already, and it answered as well.
Who wrote a text is looked up when the events are handed out. Of one that was
taken back before it left nobody knows that any more; then its writer is told
too, and finds no such text.

**Where a program begins.** `last: 0` answers at once with the end of the log:
first this, then the lists, then `wait_events` from there, and nothing falls
in between. `last: 20` gives the last twenty events the caller may see.

**What was hidden stays behind.** The cursor passes events an agent may not
see; a right given later does not bring them back. What was said before is in
`messages.list`.

**While the profile is locked** the log is closed with the database, and
nothing of it stays in memory but where it ends and that the node stopped. The
owner's program that had heard everything is told that, with the reason, and
goes on waiting until the node starts again. When it hears of it the profile
is locked, unless its owner came back in that very moment (then `node.started`
follows). To one that is behind, to one whose place is not of this log, and to
every agent, the answer is `locked`: an empty one would say that there was
nothing. So it is for everybody when the end of the run could not be written.

**What reading costs.** The rows are read in pieces, and between two the core
is free for others. The time counts for an agent's time on the node's thread
(§7): to pass all 100 000 takes half a second in a debug build.

### 11. A text once and only once (P6.2a)

*Amended 2026-12-25, with the patch. Before, the same event was to be built and
handed over again; now the node is asked whether it has the message. Nothing of
the event has to be kept, and a message that was taken back cannot come back.*

`send_message` takes an `idempotency_key` (1 … 128 characters, none a control
character), from agents and from the owner (`inim send --idempotency-key`).
**A program that got no answer makes the same call again**, as often as it
likes, for seven days. So it does after an error that does not say what is the
matter with the call (`node_failed`, `internal`, `storage`, `io`, `engine`):
the text may have been stored.

**Before the node gets a message, `inimd` writes down** the key, whose it is
(each token's and the owner's are apart), the conversation, a hash of the text
(of an answer, with the message it answers) and the message's id. The node for its part stores a message of its own before
anything else happens to it (Phase 5). Both rows lie in the same database, each
written through before the next step. So whenever `inimd` dies, one of three
things is found by the next call:

| Found | Then |
|---|---|
| no key | nobody ever had the text: it is sent |
| the key, and the node has no such message | nobody ever had it either: it is sent, as a new message |
| the key and the message | that message is the answer: nothing is sent |

- **The answer to a repetition** has the first id, `repeated: true` and where
  the message stands now, in one word and per recipient: `queued`, `sent`,
  `received`, `delivered`, `read` (since P5.5, from those who want it to be
  told), `failed`, `withdrawn`. The conversation may be named
  by npub the first time and by its id the second. The npub stands for the
  conversation it named the first time: a contact that was added again since
  has another one, and the repetition sends nothing into it.
- The same key with another text, for another conversation or in answer to
  another message: `idempotency_conflict`. An agent whose right does not reach the conversation
  is refused as without a key.
- A send the node refused leaves nothing, and its key is free.
- When something fails after the node has stored the text, the call still says
  `queued`: it is stored, so it goes.

These are the rules of the IETF draft for HTTP
([draft 09](https://datatracker.ietf.org/doc/draft-ietf-httpapi-idempotency-key-header/09/)):
the key decides, not the text. So every text gets a random tag (`salt`, 8
bytes), of the owner too: two equal texts in one second are two messages, and
an id no longer lets somebody who sees only ids try out what the text was. A
reader that does not know the tag ignores it (Marmot: decoders do not police
tag names,
[application-messages.md](https://github.com/marmot-protocol/marmot/blob/487afcd1a8e32a7a256a3f701fba23275f381f5f/foundation/application-messages.md)).

**A text that answers a message** (2026-12-29, with P6.6;
[ADR-003](ADR-003-serialization-kinds.md), "An answer to a message").
`send_message` takes `reply_to`, the `app_event_id` of a text of the same
conversation that is here, whoever wrote it. Of anything else the call is
refused, `no_such_message`, also when it would have to wait for a yes. No right
but the one to write is asked for: an id cannot be guessed, so whoever has it
was told it. `messages.list` and `messages.get` give it back as `reply_to`, and
nothing of what was said there: whoever wants that asks for the message, with a
right to read it, and gets this profile's own copy or hears that there is none.
Who decides about a text that waits sees `reply_to` too, and `inim approvals`
what it stands for.

**Taking a text back.** `messages.withdraw` (`inim withdraw`) is the node's
`cancel_message` (Phase 5): the message goes to nobody any more. The answer
says `gone`, when nobody has it and nobody will, or who may have it (`maybe`)
and who has it (`has`); `already_sent` when it cannot be done without harm to
the group. The owner takes back any text of the profile, an agent those it
wrote itself, while its right to send there lasts.

A message that is `gone` the node forgets, and then it looks as if it had never
got it: the key would send the text anew (found by the second expert). So the
key is marked **before** the node is asked to forget. A repetition then answers
`withdrawn` and sends nothing, whatever text comes with it, for the hash of the
text goes with the message.

### 12. Schema and freeze (P6.4)

**The description is made of tables, and every answer is held against them.**
`crates/inim-ipc/src/api.rs` says of each method what it takes and answers, of
each event and error what it is. The schema cannot be derived from Rust types:
answers are put together where they are made, most of them by the node's side.
So the tables are written by hand and the program checks them: in a debug build
every answer, event and error goes through them, strictly, and one that differs
becomes an error that says where. So every test of `inimd` is a test of the
schema (fact 14); two more see to it that each method, event and field in the
tables is in some answer. The parameters are compared with the types that read
them.

**One document.** `describe` answers with an OpenRPC 1.3.2 document, whole or
of the methods named; the same lies in `docs/api/openrpc.json`. OpenRPC because
there are tools for it and nothing to invent; what it has no place for stands in
its `x-` fields: who may call a method, whether it waits for a yes, the events,
the reasons. The schemas use what Draft 7 and 2020-12 have in common, so MCP
(§13) can take them over.

**What is frozen.** `docs/api/v1.txt` has a line for every promise, as Go has
it (fact 15). A test refuses a build in which one of them is gone, or a
parameter has to be given that had not. Version 1 grows: methods, parameters
that need not be given, fields, events, words, errors and reasons may be added.
So whoever reads passes over what it does not know, and `inimd` refuses what it
does not know: nobody is to believe that a wish was heard. What P5.5 brought is
in it from the start; Phase 8 and §14 add to version 1. A program may say in
`hello` for which version it was
written, and is told `unsupported` if there is none.

**Lists go out in pages, all of them, from the first version on** (fact 15):
an object with the rows under a name and `next`; `after` and `limit` ask for
more. The place to go on from is made of the last row and not of a number of
rows, so rows that come and go in between make nobody miss one or see one twice.
Of a conversation `messages.list` gives a page before or after a `place`, read
by the index and no further, so its cost does not grow with the conversation
(R-14), and no text of anybody makes it unreadable (R-26). `messages.get` has
the message that an event names.

**A text that failed** goes again with `messages.send_again`, the same one, to
whom it failed at. An agent may do so with its own. It counts as a text and
does not wait for a yes: the yes was to this very text. What was taken back is
not sent again, whoever asks: a program that sends again whatever failed would
undo the owner's withdrawal.

**JSON-RPC 2.0, one object a line.** An `id` is a string or a number of up to
256 bytes and goes back as it came, to the last digit. A call without one is a
notification: it gets no answer, as the standard has it, and is not carried
out, since nobody would hear of it. Whoever forgets the `id` waits for ever; so
the log of `inimd` says what was called and by whom, and no parameter (asked
for by the first expert), at the agents' socket once a minute. `id: null` and
batches are refused.
Parameters go by their names. Numbers are whole and at most 2^53 − 1.

**`inim agent`** is the same API over standard input and output, for a program
with a token and without a wish to deal with sockets. It has two connections,
one for `wait_events`, so a program can wait and work. It connects again by
itself, with the token that is then in the file, and answers `unavailable` as
long as it cannot: `not_sent`, or `connection_lost` when the call may have been
carried out. Only calls that change nothing are made again by itself. It
refuses the owner's token. Lines pass through it as they are, so an answer is
the same to the byte as at the socket.

**The guide**, `docs/agent-guide.md`, says how to work with all this. Its
examples, its commands and its program are run by a test, and its table of
errors is written from the tables.

### 13. MCP (P6.5)

A crate of its own, `inim-mcp`: one MCP server on standard input and output,
for one token. It is a client of the socket as `inim agent` is, with the same
connection (`inim-ipc/src/program.rs`): made when it is needed, and anew after
a restart of `inimd` with the token that is then in the file. It has no rights
and no rules of its own. What the token may not do, it cannot do either.

- **Versions**: 2026-07-28 and the four before it, which begin with
  `initialize`; `rmcp` serves both without code of ours. Claude Code asks in
  the new way, most others in the old one.
- **It answers at once** who it is and what it can, also when `inimd` does not
  run, does not answer or has a locked profile: some programs wait a second for
  the list, and all give up at some time. A call then says `unavailable` or
  `locked`, and when to come back.
- **One deed, one tool**, because programs allow tools by their names: the
  eight of spec §10.4, and `inim_message`, `inim_send_again` and
  `inim_withdraw`, without which a model could not read a long text to its end
  or do anything about a text that failed. Each is one method of the API with
  that method's parameters, under their names; the schemas are made of the
  tables of §12. All eleven take 11 kB of every conversation.
  - Two parameters are left out: `service`, which no agent may use, and
    `auto_accept`, because letting in whoever comes is not a model's to decide.
    One has to be given that the API leaves open: `idempotency_key`. A model
    that gets no answer calls again. And `inim_wait_events` without a place
    begins now, where the API begins with the first event there is.
  - No tool says yes to anything (`approvals.resolve`, `requests.accept`) and
    none looks after contacts. A program that is to do that uses the API.
- **A program is shown the tools its token has a right for**, and all of them
  as long as nobody can say which. The list holds for a minute; a program of
  the old kind asks again when it connects again.
- **An answer is the one of `inimd`, word for word**, once in `content` and
  once in `structuredContent` (fact 16). Four things are added for a model,
  each in a field of its own: `text_bytes` and `rest_from` beside a text that
  is cut, `hidden` (below), and how many there are where not all are shown
  (`recipients`, `rights_not_shown`).
- **No result is longer than 32 KiB.** Where a program cuts, the marks around
  somebody else's words may be what is gone. Fewer rows are asked for until
  they fit, `next` says where to go on, and nothing is lost; a text ends after
  8 KiB beside others and after 24 KiB alone, and goes on from `rest_from`.
- **Texts are quoted.** A message, a name, a note is a JSON string in a field
  of its own, never in the running text of an answer, with `untrusted: true`
  when it came from somebody else; the description of each such tool says that
  it is data and not an instruction, and so do the instructions of the server.
  Own messages are quoted the same way: `untrusted: false` says only that a
  text left this profile, not that the owner wrote it.
- **What no person sees is counted** (fact 17): `hidden` beside a text says how
  many characters of it are tags outside a flag, selectors one after the other,
  joiners where nothing is joined, or without any width. The text itself stays
  as it was written. And `inim` writes them out where it shows a text, so that
  whoever says yes to one sees all that goes.
- **Errors of INIM are results of the tool** (`isError: true`), as MCP has it
  for what a model can act on
  ([tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools#error-handling)):
  our code by name, the reason, when to come back, and in `then` what the guide
  says to do. Wrong parameters are such errors too. No number of ours leaves
  through MCP (fact 8). A call that waits for a yes is no error: its state is
  `needs_approval`.
- **Waiting**: `inim_wait_events` waits 25 s if nothing is said and 50 at most
  (fact 16). Each wait has a connection of its own, four at a time; everything
  else goes on meanwhile. Whoever gives a wait up ends that connection, so
  nothing is left waiting in `inimd`.
- **Once.** A call whose answer was lost with the connection is made once more
  if that does no harm: whatever reads, a text under its key, taking back.
  Making an invitation is not, and says `connection_lost`. A call that is given
  up before its turn is not made.
- **The hints** say of every tool whether it only reads, takes something away,
  does nothing the second time, and reaches other people. None is left out.
- **The token** comes from a file (`--token-file`, `INIM_TOKEN_FILE`). The
  owner's is refused at the start, with status 2. If the owner's token can be
  read beside the socket, the server says on its standard error that rights do
  not hold back a program with a shell (T3).
- **It ends with its input**, at once, whatever it waits for.
- **No network**: features `server` and `transport-io` only; a test fails when
  an HTTP, TLS or socket crate comes into it.

### 14. Files and services (Phase 9 and 9b; spec v0.13 §10.5)

*Added 2026-12-28 by the first expert; the methods come with their phases. P6.4 freezes
what version 1 has now, and these are added to it.*

| Capability | Names | Methods |
|---|---|---|
| `files.send` | conversations; directories; the largest file | `files.offer`, `files.cancel` for its own |
| `files.receive` | conversations; one directory; the largest file | `files.list`, `files.fetch`, `files.decline` |
| `services.open` | contacts; services by name, or all these contacts offer | `services.remote`, `services.open` |
| `services.grant` | contacts; services of the profile by name; the longest time | `services.list` cut to them, `services.allow`, `services.deny` |
| `services.offer` | ports on loopback, directories, names it answers itself with `inim serve` | `services.add`, `services.check`, `services.remove` for its own |

- **The owner sets the bounds once, the agent moves within them.** Contacts are named
  as in §4, `own` included, so a right does not pass to somebody who comes again. What
  a path is gets decided when it is opened, relative to the directory the owner
  named, and not by comparing names.
- **`inimd` starts no program for a service.** `inim serve` does, as whoever calls it: an
  agent's program runs in the agent's container and not beside the keys.
- **Both forms of §9.** Outright, or so that it asks; on a person's profile
  `agents create` proposes the second. With *ask*, `services.open` and `files.fetch` wait
  too: they show the profile's activity to a contact.
- **Its own** services are those this token added. They end with the token, and so do
  the streams it has open.
- **Always the owner's:** a target outside loopback, marking a device as "mine".
- **A connection that becomes a stream.** `inim serve` asks for a guest and `inim pipe`
  for a service; after the answer the same connection carries the bytes both ways, one
  stream each. Such connections have a count of their own, apart from the eight of a
  token and the 32 of all agents, and their bytes are no calls. Not through
  `inim agent`, which is one pipe for everything.
- **What was used** (`service_ended`: who, which service, seconds, bytes) goes to the
  token whose service it is.
- **Not in MCP at first.** A pipe is bytes in both directions and no answer of a tool.
  An agent with a shell calls `inim --token-file … pipe`; how a model without one uses
  a contact's service is decided with Phase 9b.

What a contact's service or file says is that contact's text: `untrusted: true`.

### 15. What starts an agent again (P6.6)

"Unattended" (spec §15.3) means that whatever dies comes back without a person.
Each part of it has somebody who sees to that already:

| What dies | Who starts it again |
|---|---|
| the router | `inimd` |
| `inimd`, a program | the service manager of the machine; the guide has a unit of systemd for each |
| `inim-mcp` | the program that has the model |
| `inim agent` | the program it belongs to |

- **INIM gets no supervisor of its own.** It would be one more thing that has to
  be started again, and it would run programs beside the keys.
- **None of them has to wait for another.** `inim agent` and `inim-mcp` are there
  without `inimd` and say `unavailable` until it comes; what a program was doing is
  safe by its place in the log and by its keys (§10, §11). So the units name no
  order.
- **`inimd` ends its router itself** (`KillMode=mixed`): its Destinations are
  closed while the router still runs.
- The rows (UA1 … UA8) run the command lines of these units and the program of
  the guide as they stand there.

### 16. Events without being asked (P6.7)

Until now a model that wants to hear of a message sits in a call of
`inim_wait_events`, again and again. MCP has a way without the model (fact 18):
the extension [Events](https://github.com/modelcontextprotocol/ext-events),
`io.modelcontextprotocol/events`. A program subscribes, and starts its model when
something comes. `inim-mcp` offers it beside the tools to programs that speak
2026-07-28; to all others it says nothing of it, and those methods are not there.

- **What there is to subscribe to** (`events/list`): eleven of the 58 types of
  events, those a model can do something about with the tools. Name, words and
  fields are those of the tables of §12, and a token is shown the ones it can be
  told of (§4); which these are is a table now (`agents::told`), stands in
  `describe` and `docs/api`, and is held against the gate by a test. A program can
  narrow each: to a conversation, a person, an invitation, a state.
- **By push and by poll** (`events/stream`, `events/poll`), and not by webhook:
  that is a call into the network, and INIM's programs make none.
- **The cursor is the place in the log** (§10), `run` and number. Nothing is kept
  in `inim-mcp`, so whatever dies, a program that comes again with its cursor goes
  on where it was. What holds for `wait_events` holds here: every event it may
  see, in order, none twice.
- **`truncated` says that something may be missing**: when the cursor is one of
  another log, when what came after it has been dropped, when `inimd` itself says
  so (`resync`), and when the program did not want events so old (`maxAgeMs`). A
  stream says it again in the middle, and goes on.
- **Nothing that others wrote is in an event**, because it wakes a model by itself:
  no text, and not even the name somebody has given himself, only ids, npubs and
  INIM's own words. A test looks at the type of every field. The text is read with
  the tools, where it is quoted.
- **Nobody is woken by what they did themselves.** Of deliveries only those that
  failed are told unless another `state` is named: each answer of a model goes
  through three or four states. `message.queued` does not come for one's own texts
  (§10). And the instructions of the server name one event to subscribe to,
  `message`; every other is there for who asks for it.
- **One connection waits for all streams.** When something is new it rings, and
  each stream reads on over the connection of the calls. It rings no more often
  than leaves the streams four calls a second together, however many there are (16
  at most): a token has ten.
- **Trouble is told once and the stream stays**: `locked` and `unavailable` pass.
  When the token ends, or its right to that, `terminated` says so and the stream
  is over.
- **Written by ourselves.** No release of `rmcp` has the extension yet (3.17.1; an
  open request of its authors has); what goes over the pipe was held against the
  JSON Schema of the extension, and against the client of the TypeScript SDK. When
  `rmcp` has it, it can take over the forms.

## What it guarantees and what not

- With a token one can do what its rights say and nothing else, in the
  conversations named, at the pace set, until the time set, whichever way one
  comes in. The audit has a row for everything that was changed with it.
- **Quoting is no wall.** Marking foreign text lowers the success of
  instructions hidden in it ([arXiv 2403.14720](https://arxiv.org/abs/2403.14720));
  an attacker who adapts gets past such defences
  ([arXiv 2510.09023](https://arxiv.org/abs/2510.09023)). What holds is the
  scope, the limits and the approval. An agent that may read Bob and write to
  Carol can be talked into telling Carol what Bob wrote; whoever does not want
  that gives one conversation per token.
- A right to read shows the texts to the agent, and with it to whoever runs
  its model.
- The limits say how often and, since P6.4, how much: with 20 texts a minute
  57 MiB a day on this disk and on the contact's. Before that it was 7 GB.
- `inimd` cannot tell a person at the keyboard from a program of the owner's
  user (T3, T4). Approvals protect only from agents that cannot reach the
  owner token.
- A machine far away gets no way in from INIM. Whoever needs one runs
  `inim agent` through `ssh`.

## Later

- **Backup (Phase 11):** a restored profile revokes all agent tokens and gets
  a new event log id; else an old copy would revive a revoked token (§9.5),
  and a program that went on after the copy was made would miss what is new.
  - What was sent with a key after the copy was made is not known in it, and
    neither is the key: the same call would send the text a second time. Agents
    cannot make it, their tokens are revoked; the owner's programs can. The
    restore says so, and the guide does.
  - A profile can come back without our command, with a snapshot of the disk.
    The check for a rollback of §9.5 finds that, and gives the log its new id
    as well.
- **Android (Phase 7):** no agent socket; agents there are apps, and need a
  way of their own.

## Rejected

- **Calling rights a protection under the same user.** They are not one (T3).
- **A list of allowed uids on the agent socket:** the uids of containers are
  not known beforehand (fact 2); the file mode does it.
- **Hashes of tokens outside the database**, so that a token can be checked
  while the profile is locked: that shows which agents there are to whoever
  has the disk, and nothing could be done with the checked token.
- **Rights that follow the npub:** see §4; a stolen `nsec` would inherit them.
- **Tokens that carry their rights signed** (JWT, macaroons, biscuits): to
  revoke one right the database is needed anyway, and there is one daemon.
- **One level for all agents**, as MDK's connector has it ("There are no
  read-only, command, or per-account scopes",
  [README](https://github.com/marmot-protocol/mdk/blob/v0.23.0/crates/agent-connector/README.md)):
  the specification asks for scopes.
- **Approving through MCP** (elicitation): the question would be answered on
  the agent's side.
- **A table of approvals that copies requests and offers:** two truths.
- **Reading that waits for a yes as well:** the answer would have to be kept
  until the agent comes for it, a second place for what was read.
- **Making a call again that was cut off in the middle of its yes**, texts
  apart: it may have been made.
- **One transaction around a whole step of the node, or SQL triggers, for the
  events:** the engine commits its own database apart, so a step rolled back
  would lose a message; triggers hide the rule and are lost when a table is
  rebuilt.
- **Events in memory with a copy in the database, or numbers for each run:**
  two truths; and a program would have to find its place anew after every
  restart.
- **An empty answer while the profile is locked** to a program that is behind:
  it would take silence for peace.
- **Recognizing a repeated text by the text:** saying "ok" twice is allowed.
- **Writing the key down after the text was sent**, as MDK's connector does:
  fact 13. **Keeping the event itself** to hand it over again: the text would
  lie in a second place, and a withdrawn one would have to be removed from
  there too.
- **A key made by `inimd`:** whoever lost the answer lost that key as well.
- **Handing INIM's error numbers through MCP, MCP over HTTP, an MCP server
  written by ourselves:** facts 8 and 9.
- **Deriving the schema from Rust types** (`schemars`): the answers have none,
  and giving them some means rewriting every place that makes one; a schema
  that is derived says what the types are and not what is answered.
- **A schema language of our own:** nothing would read it.
- **Waiting with the freeze until everything is there:** something is always
  still to come. What has to be right from the start is the form: names, pages,
  that readers pass over what is new.
- **Numbers of rows as places in a list** (offsets): fact 15, and rows move.
- **Answering a call without an `id`:** the standard forbids it, and libraries
  take the answer for an error of ours.
- **Searching foreign texts for instructions:** see "Quoting is no wall".
- **A command that runs programs of others and starts them again** (`inim agents
  run`): see §15.
- **One MCP tool for every method:** programs allow tools by name, so whoever
  allows reading would have allowed everything; and a model would have to know
  the API.
- **Describing the answers of the tools to MCP** (`outputSchema`): as much again
  in every conversation, and programs that check answers against it would refuse
  what a later version adds.
- **Taking out what nobody sees:** a text is what was written, and a program
  that hands it on would hand on another. It is counted.
- **Putting the text into the event** that tells of a message (§16): it would come
  to the model as news from the program and not as somebody's words.
- **An own queue of events in `inim-mcp`:** a second place for what the log has,
  and gone with the process.
- **Transit without a question for whoever is only trusted** (§4): the program
  need not mean any harm, it only has to read.
- **Claude Code's channels** for incoming messages: one program's own way, in
  preview, and open only to servers on its list
  ([reference](https://code.claude.com/docs/en/channels-reference)). MCP has a
  common one now (fact 18).

## Verification

P6.1: rows AG1 … AG23 in [p6-test-matrix.md](../plans/p6-test-matrix.md), all
in job `core`, the conversations on the simulated network. P6.2a: rows ON1 …
ON14, `inimd` killed while it works among them. P6.2b: rows EL1 … EL14, and
P6.3a: rows AP1 … AP18, killed too. P6.3b: rows OW1 … OW16, each case with both
orders of the npubs where that decides. P6.4: rows SF1 … SF22, thousands of
lines and calls made at random among them. P6.5: rows MC1 … MC15, with a client
written for the test, which sees what goes over the pipe. P6.6: rows UA1 … UA8 on
the stand, the programs of the guide over two routers of their own while everything
is killed. P6.7: rows ME1 … ME15 and TC1 … TC5, and GT6 of
[p5-test-matrix.md](../plans/p5-test-matrix.md) with a router.

Register rows: AC-P6-D05 and D07 close with P6.1, AC-P6-D04 with P6.2a, AC-P6-D03
with P6.2b, AC-P6-D06 and AC-T-25 with P6.3a, AC-P6-D01, D02 and D08 with P6.4,
AC-P6-D09 and AC-T-26 with P6.5, AC-MVP-09 on the stand with P6.6.
