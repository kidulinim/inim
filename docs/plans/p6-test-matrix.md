# Phase 6 — test matrix

Criteria fixed **before the first CI run** of each patch (plan:
[p6-plan.md](p6-plan.md); decisions: [ADR-015](../adr/ADR-015-agent-api.md);
spec v0.12 §13 Phase 6). A criterion changes after its first CI run only with
an owner decision, recorded here with the date. Results: `p6-results.md`.

Job `core` of workflow `build-core`, every test of the workspace. The stand
gets its row with P6.6.

## P6.1 — access: tokens, rights, agent socket, limits, audit

**Where the tests are**

| Tests | What they run |
|---|---|
| `crates/inimd/src/agent_gate/tests.rs` (**sim**) | the steps of an agent's call and the filter of events, with real nodes on the simulated network, the jobs of `node_api.rs` and a core in a temporary profile |
| `crates/inimd/tests/agents.rs` (**daemon**) | `inimd` as a process, attached to sockets where nothing listens, as rows NU1 … NU10 |
| `crates/inim-core/tests/agents.rs` (**core**) | tokens, rights, audit and migration in the database |
| `crates/inim-ipc`, unit tests (**ipc**) | method table, numbers |
| `crates/inim-cli/tests/agents.rs` (**cli**) | `inim` against a running `inimd` |

An agent's call that is "refused" answers `permission_denied`. "The same
answer" means the same bytes after the request's `id`. In the rows on the
simulated network Alice has a conversation with Bob, one with Carol, and one
of all three; a stranger is an npub she never met.

| Row | Test | Pass criterion |
|---|---|---|
| AG1 | `ag1_tokens` (daemon, core) | the token is `inim-agent-v1.`, 16 hex digits, a point, 64 hex digits; two tokens have no part in common. The secret is found nowhere else: not in the answers of `agents.list`, `info`, `describe`, `list_audit_log`, not in the daemon's log at level `debug`, not in any column of any table of the opened `inim.db`; the row holds SHA-256 of the domain string, the id and the secret. Without `ttl_s` it ends after 90 days (± 2 s); 0 and 366 days and a second are `invalid_params`; `agents.renew` sets a new end, also of a token that has ended, not of a revoked one. A name has 1 … 64 characters and no control character (`invalid_params`) and one live token (`refused`, reason `agent_name_taken`); the 65th live token is `refused`, reason `agents_full`. With one bad entry in `capabilities` (unknown; `read` without a conversation; `invite.create` with one; a stranger's npub; `group.manage`, `transit.configure`, `identity.export`) nothing is made |
| AG2 | `ag2_hello` (daemon) | `hello` with a token answers exactly `api_version`, `daemon_version`, `state`, `agent`, the last with id, name, end, limit and rights and nothing else. A wrong secret, an unknown id, a token that has ended, a revoked one, a malformed one, no `hello` as the first request: the same answer `unauthorized` and the end of the connection. The owner token at the owner's socket gives what it gave (rows D1, E1 … unchanged) |
| AG3 | `ag3_locked_profile` (daemon) | while the profile is locked, `hello` with a good, a wrong and a revoked token gets the same answer, `locked` with `retry_after_s` 5, and the end of the connection; a malformed one `unauthorized`. A connection open when the profile locks: every call but `describe` and the owner's methods answers `locked`, a `wait_events` waiting with 60 s ends with it within 2 s of the lock; after `unlock` the same connection works; a token that ended meanwhile: `unauthorized`. `unlock` from an agent is refused, locked or not, and the profile stays locked |
| AG4 | `ag4_closed_by_default` (ipc, daemon) | the table of ADR-015 §4, written once more in the test: for each of the 52 methods and each of the 8 capabilities, a token with that capability alone gets past the gate exactly where the table says; everywhere else it is refused with `needs`; the methods of the owner are refused to a token with all eight, `needs` `owner`. A method without an entry is the owner's. A token without rights has `hello`, `describe`, `info`, `wait_events`. `describe` names the capability of every method. After all refusals no table but `audit_log` has changed |
| AG5 | `ag5_read_scope` (sim) | an agent that may read Alice's conversation with Bob gets its texts by Bob's npub and by the group id, Bob's with `untrusted: true`. Carol's npub, Carol's group id, the group of three, a stranger's npub and a random id: the same answer, refused, `needs` `read`. `contacts.list`: Bob alone, and of his conversations this one alone. `send_message` to Bob is refused. With `read` for all it reads all, and a stranger is `no_conversation` as for the owner |
| AG6 | `ag6_send_scope` (sim) | an agent that may send to Bob does, by npub and by group id; Bob reads the text; the answer has the fields the owner gets. Carol, the group of three, a stranger, a random id: the same answer, refused; Alice's `messages` has no new row and nobody reads anything within an hour of the network's time. `messages.list` for Bob is refused |
| AG7 | `ag7_contact_added_again` (sim) | Bob comes back in both ways: both had removed each other; or he removed Alice and asks again, and she accepts. An agent with `read` and `send` for the former conversation: sending by npub, by the new and by the former id is refused, reading the new one too; reading the former one works; `agents.list` calls both rights `former`. `agents.grant` with the npub gives the new conversation, and there both work. For the owner `send_message` by npub goes to the new conversation, at both ends |
| AG8 | `ag8_rights_end_at_once` (daemon) | a right given to an agent that is connected holds from its next call on. One of two rights revoked: the next call for it is refused, the other works. A right that ends in 5 s holds at once and is refused after 6 s; a token that ends in 5 s: after 6 s the next call is `unauthorized` and the connection ends. `agents.revoke` of a token with three connections, one waiting in `wait_events` with 60 s: all three end within 2 s, `connections_closed` 3, `hello` is `unauthorized`; another agent's connection and its waiting call go on |
| AG9 | `ag9_events` (sim) | messages with two contacts and in the group of three, an enrollment by an invitation, a search, a removal, a request that waits: an agent with no right, and one with each single capability, `read` and `send` for Bob, gets exactly the events ADR-015 §4 gives it, `read` for all those of all conversations. An event of a type the filter does not know reaches the owner and no agent. 500 hidden events while an agent waits 3 s: it waits its time out, gets none, and `next` is the last id; a visible one after them wakes it within 2 s, with its id. `limit` counts visible events. A right revoked while it waits: the next message is not shown |
| AG10 | `ag10_info` (daemon) | an agent's `info` has exactly `api_version`, `daemon_version`, `state`, `npub`, `node`, `agent`; none of its values holds the profile's path or id, a socket, a number of the node's counters, or the id or name of another agent. The owner's `info` has what it had, and the agent socket, its group and the number of agents and their connections |
| AG11 | `ag11_its_own` (sim) | the owner and two agents each make an invitation and a search: `invite.list` and `search.list` show each agent its own; `invite.state`, `invite.revoke`, `enrollment.state`, `search.now`, `search.withdraw` with another's id answer the same as with an unknown one (`not_found`), and nothing changes. With `contacts.manage` the lists are whole. Somebody uses the first agent's invitation: the first agent sees `enrollment.request`, the second does not |
| AG12 | `ag12_auto_accept` (sim) | `invite.create` with `auto_accept: true` from an agent with every capability: refused, `needs` `owner`, no invitation made; the owner gets one |
| AG13 | `ag13_rates` (sim, on the test's clock; daemon) | 100 calls at once pass, the next is `rate_limited` with `retry_after_s`, and after that time one passes; within any minute no more than 700. With 5 texts a minute the sixth is `rate_limited` and is not sent, counted over all conversations, and other calls pass. After calls that took 5 s of the node's thread the next is `rate_limited`. Another agent and the owner are not held up. After `lock` and `unlock` the counts are as before |
| AG14 | `ag14_audit` (sim) | every changing method, by an agent with every capability and by the owner, with texts, names, notes, petnames and URIs that occur nowhere else: the rows are those of ADR-015 §8, with actor, action, outcome and the keys of `detail` as listed in the test; none of those strings, no token and no whole npub is in `audit_log`. 100 equal refusals within 10 s: at most two rows, whose counts add up to 100. A rejected request leaves a row with its id alone. Of 10 050 rows of one agent the last 10 000 are left, and those of the owner and of another agent are all there |
| AG15 | `ag15_row_before_the_action` (sim) | while a call's job runs its row says `failed`, `interrupted`; after it the outcome; when the job panics the row stays. When the row cannot be written (the database at its page limit) the call answers `storage`, the job never ran, no message is made |
| AG16 | `ag16_idle_lock` (daemon) | key-file profile with `lock_timeout_s` 5: one agent asks for its contacts five times a second, another waits in `wait_events`; the profile locks 5 … 15 s after the owner's last call. A job of an agent that runs for 4 s on a profile with 1 s does not hold the lock off (unit test beside NU9). NU5 and NU9 as they are |
| AG17 | `ag17_agent_socket_path` (daemon) | `inimd` does not start and makes nothing. Status 2: a relative path; the group without the socket. Status 1: a path in the profile directory; a directory that is missing, is a symbolic link, is writable by the group or by others, or (as root or with `sudo`) belongs to another user; a path longer than a socket may have; a group that does not exist; an ordinary file at the path, which is unchanged afterwards; a socket somebody answers on. A dead socket is replaced. The socket has mode 0600; with `--agent-socket-group` 0660 and that group; after `shutdown` it is gone. Without the option there is no second socket |
| AG18 | `ag18_another_user` (daemon) | a program with uid 65534 and the socket's group: `hello` with an agent token and a call work; the owner token is `unauthorized`; without the group the system refuses the connection, as it does at the owner's socket. The test prints `AG18 another user: ok`; without root and `sudo -n` it prints `AG18 SKIPPED`, which the evidence check takes for a failure |
| AG19 | `ag19_connections` (daemon) | the ninth connection of a token gets `rate_limited` and its end. With 32 connections of agents at the owner's socket and 40 silent ones at the agent socket, `inim info` answers within 5 s. A connection that says nothing is closed after 10 … 15 s, at both sockets, and then an agent gets in |
| AG20 | `ag20_error_numbers` (ipc) | every name in `ERROR_CODES` but the five of JSON-RPC has a number outside −32768 … −32000; `locked` −31002, `access_revoked` −31020, `permission_denied` −31022; no name has changed |
| AG21 | `ag21_cli` (cli) | `inim agents create` with each option, `list`, `grant`, `revoke`, `revoke --right`, `renew`, as text and as JSON. The token file is made with 0600 and not overwritten, and then the token is not printed; without `--token-file` it is printed once. `inim --token-file F contacts list` and `messages` work as that agent, at the owner's and with `--socket` at the agent socket; a token file others can read is refused. A refusal: exit status 1 and the missing capability in the text |
| AG22 | `ag22_existing_profile` (core) | a profile left by each earlier migration, with rows in its tables, opens: the three new tables are there and empty, every other table has the rows it had, also after it is opened a second time. Row P1 (names clear of the engine's) as it is |

**Closed rows of earlier phases stay as they are:** D1 … , E1 … , K, C, M,
NU1 … NU13, P1.

**To be broken on purpose** before the delivery, each in a copy of the tree;
the row named has to fail. The outcome goes into `p6-results.md`.

| # | Broken | Row |
|---|---|---|
| M1 | the secret is not compared | AG2 |
| M2 | the end of a token is looked at in `hello` only | AG8 |
| M3 | a locked profile answers a wrong token differently | AG3 |
| M4 | a method without an entry passes | AG4 |
| M5 | `messages.list` without the scope check | AG5 |
| M6 | a stranger gets `no_conversation` | AG5 |
| M7 | the scope is compared by npub instead of by conversation | AG7 |
| M8 | `send` into the former conversation passes | AG7 |
| M9 | the check comes after the job | AG6 |
| M10 | an unknown type of event passes the filter | AG9 |
| M11 | `next` stays before hidden events | AG9 |
| M12 | rights read once, when the wait begins | AG8, AG9 |
| M13 | another's invitation can be revoked | AG11 |
| M14 | texts counted per conversation | AG13 |
| M15 | an agent's call counts as activity | AG16 |
| M16 | an agent's call holds the idle lock off | AG16 |
| M17 | the audit row written after the job | AG15 |
| M18 | the petname in `detail` | AG14 |
| M19 | a directory writable by the group is taken | AG17 |
| M20 | whatever lies at the path is deleted | AG17 |
| M21 | the owner token works at the agent socket | AG18 |
| M22 | agents and owner share the 32 connections | AG19 |

## P6.2 … P6.6

Written before the first CI run of each patch. What each has to show is in
[p6-plan.md](p6-plan.md) §3 and ADR-015 §9 … §13.
