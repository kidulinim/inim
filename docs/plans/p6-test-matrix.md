# Phase 6 — test matrix

Criteria fixed **before the first CI run** of each patch (plan:
[p6-plan.md](p6-plan.md); decisions: [ADR-015](../adr/ADR-015-agent-api.md);
spec v0.12 §13 Phase 6). A criterion changes after its first CI run only with
an owner decision, recorded here with the date. Results: `p6-results.md`.

Job `core` of workflow `build-core`, every test of the workspace. The stand
gets its row with P6.6.

## P6.1 — access: tokens, rights, agent socket, limits, audit

Written 2026-12-24 with the plan; **amended 2026-12-25, before the first CI
run**, after the reviews of the first and the second expert and with the code:
rows AG1, AG3 … AG5, AG7 … AG9, AG11, AG13, AG14, AG16 … AG18, AG21, the new
row AG23 and the faults M23 … M38.

**Every row was met in the first CI run**
([51695187946](https://github.com/kidulinim/inim/actions/runs/51695187946),
`96ff569`, 2026-12-25); none has changed since.

**Where the tests are**

| Tests | What they run |
|---|---|
| `crates/inimd/src/agent_gate/tests.rs` (**sim**) | the steps of an agent's call on the node's thread and the filter of events, with real nodes on the simulated network, the jobs of `node_api.rs` and a core in a temporary profile |
| `crates/inimd/src/agents.rs`, `src/server.rs`, unit tests (**unit**) | the limits by a clock of their own; the idle lock and the node's time, with a node whose router never answers |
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
| AG1 | `ag1_tokens` (daemon), `ag1_token_in_the_database`, `ag1_rights_over_a_restart` (core) | the token is `inim-agent-v1.`, 16 hex digits, a point, 64 hex digits; two tokens have no part in common. The secret is found nowhere else: not in the answers of `agents.list`, `info`, `describe`, `list_audit_log`, not in the daemon's log at level `debug`, not in any column of any table of the opened `inim.db`; the row holds SHA-256 of the domain string, the id and the secret. Without `ttl_s` it ends after 90 days (± 2 s); 0 and 366 days and a second are `invalid_params`; `agents.renew` sets a new end, also of a token that has ended, not of a revoked one (`refused`, `agent_revoked`). A name has 1 … 64 characters and no control character (`invalid_params`) and one live token (`agent_name_taken`); the 65th live token is refused (`agents_full`), and the 257th right of a token (`agent_rights_full`). With one bad entry in `capabilities` (unknown; `read` without a conversation; `invite.create` with one; a stranger's npub; an unknown group; a right that ends after 0 s; `group.manage`, `transit.configure`, `identity.export`) nothing is made. Tokens, rights and who made what are the same after a restart |
| AG2 | `ag2_hello` (daemon) | `hello` with a token answers exactly `api_version`, `daemon_version`, `state`, `agent`, the last with id, name, end, limit and rights and nothing else. A wrong secret, an unknown id, a token that has ended, a revoked one, a malformed one, no `hello` as the first request: the same answer `unauthorized` and the end of the connection. The owner token at the owner's socket gives what it gave (rows D1, E1 … unchanged) |
| AG3 | `ag3_locked_profile` (daemon) | while the profile is locked, `hello` with a good, a wrong and a revoked token gets the same answer, `locked` with `retry_after_s` 5, and the end of the connection; a malformed one `unauthorized`. A connection open when the profile locks: every call but `describe` and the owner's methods answers `locked`; a `wait_events` waiting with 60 s is answered within 2 s of the lock, with the event `node.stopped` or with `locked`; after `unlock` the same connection works; a token that ended meanwhile: `unauthorized` and the end of the connection. `unlock` from an agent is refused, locked or not, and the profile stays locked |
| AG4 | `ag4_method_table` (ipc), `ag4_closed_by_default` (daemon) | the table of ADR-015 §4 is written once more in the test and is the program's. For each of the 52 methods and each of the 8 capabilities, a token with that capability alone gets past the gate exactly where the table says (its parameters are not well-formed, so that nothing is done: `invalid_params`); everywhere else it is refused with `needs`; the methods of the owner are refused to a token with all eight, `needs` `owner`. A method without an entry is the owner's. A token without rights has `hello`, `describe`, `info`, `wait_events`. `describe` names who may call each method, to the owner and to agents alike. After all refusals the owner's lists (invitations, links, searches, contacts, blocked, agents, settings) are what they were, and the audit log has the refusals |
| AG5 | `ag5_read_scope` (sim) | an agent that may read Alice's conversation with Bob gets its texts by Bob's npub and by the group id, Bob's with `untrusted: true`, and none of the profiles the two nodes sent each other, which the owner gets: not with `service: true` either, and they do not count for its `limit`. Carol's npub, Carol's group id, the group of three, a stranger's npub and a random id: the same answer, refused, `needs` `read`. `contacts.list`: Bob alone, with this conversation alone. `send_message` to Bob is refused. With `read` for all it reads all, and a stranger and a random id are what they are for the owner |
| AG6 | `ag6_send_scope` (sim) | an agent that may send to Bob does, by npub and by group id; Bob reads the text; the answer has the fields the owner gets. Carol, the group of three, a stranger, a random id: the same answer, refused; Alice's `messages` has no new row and nobody reads anything within an hour of the network's time. `messages.list` for Bob is refused |
| AG7 | `ag7_contact_added_again`, `ag7_two_present_conversations` (sim) | Bob comes back in both ways: both had removed each other; or he removed Alice and asks again, and she accepts. **Between her yes and the new conversation** an npub names none: `no_conversation` for the owner, for an agent that may send to all, and for a right; nothing goes into the former one. After it, an agent with `read` and `send` for the former conversation: sending by npub, by the new and by the former id is refused, reading the new one too; reading the former one works, `contacts.list` shows it that one alone; `agents.list` calls both rights `former`. One that may send to all is refused by the former id (`refused`, `former_conversation`). A right given with the npub is for the new conversation, and there it works. For the owner `send_message` by npub goes to the new conversation, at both ends. **A group with Bob and Carol from which Carol was removed:** by Bob's npub `ambiguous_conversation` for the owner, for an agent that may send to all, and for a right; an agent with a right for one of the two is refused as anywhere outside it; by its id each works, and a right can be given. (So until the node keeps which conversation is a contact's own, plan §5; from then on the npub names that one, for all of them) |
| AG8 | `ag8_rights_end_at_once` (daemon) | a right given to an agent that is connected holds from its next call on. One of two rights revoked: the next call for it is refused, the other works. A right that ends in 5 s holds at once and is refused after 6 s; a token that ends in 5 s: a `wait_events` waiting with 60 s ends within 7 s, after 6 s the next call is `unauthorized`, and the connections end. `agents.revoke` of a token with four connections, one waiting in `wait_events` with 60 s, one that asks and never reads its answers: `connections_closed` 4, the others end within 2 s, that one within 5 s, `hello` is `unauthorized`; another agent's connection and its waiting call go on |
| AG9 | `ag9_events`, `ag9_every_type_of_event` (sim) | messages with two contacts and in the group of three, a group being founded, an enrollment by an agent's invitation and one by an invitation an agent used, a search, a removal, a request that waits, invitations that run out: an agent with no right, and one with each single capability, `read` and `send` for Bob, gets exactly the events ADR-015 §4 gives it, `read` for all those of all conversations; none gets a `message` of kind 30078. The same for each type of event there is, about its own object and about another's. An event of a type the filter does not know reaches the owner and no agent. 500 hidden events while an agent waits 3 s: it waits its time out, gets none, and `next` is the last id; a visible one after them wakes it within 2 s, with its id. `limit` counts visible events. A right revoked while it waits: the next message is not shown |
| AG10 | `ag10_info` (daemon) | an agent's `info` has exactly `api_version`, `daemon_version`, `state`, `npub`, `node`, `agent`; none of its values holds the profile's path or id, a socket, a number of the node's counters, or the id or name of another agent. The owner's `info` has what it had, and the agent socket, its group and the number of agents and their connections |
| AG11 | `ag11_its_own` (sim) | the owner and two agents each make an invitation and a search: `invite.list` and `search.list` show each agent its own; `invite.state`, `invite.revoke`, `enrollment.state`, `search.now`, `search.withdraw` with another's id answer the same as with an unknown one (`not_found`), and nothing changes. With `contacts.manage` the lists are whole. Somebody uses the first agent's invitation: the first agent sees `enrollment.request`, the second does not. What is another's does not become its own: a search for whom another looks for is refused (`search_open`) and the other's goes on; an invitation another has used, `enrollment_pending`. A public link asked again after a request to it has ended, by the owner or another agent: the request is the last one's |
| AG12 | `ag12_auto_accept` (sim) | `invite.create` with `auto_accept: true` from an agent with every capability: refused, `needs` `owner`, no invitation made; the owner gets one |
| AG13 | `ag13_rates` (sim), `ag13_buckets_and_windows`, `ag13_node_time` (unit), `ag13_calls` (daemon) | 100 calls at once pass, the next is `rate_limited` with `retry_after_s`, and after that time one passes; within any minute no more than 700. With 5 texts a minute the sixth is `rate_limited` and is not sent, counted over all conversations, and other calls pass. After calls that took 5 s of the node's thread the next is `rate_limited`, and the node is not asked. **Ten people an hour**, by invitation and by search together: the eleventh is `rate_limited`, also when it is a contact and would be refused. **All agents together** hold 24 open searches and 6 open invitations; one more is `refused` (`searches_full`, `invitations_full`), the owner still gets the other 8 and 2, and when one of them ends an agent gets one again. Another agent and the owner are not held up. After `lock` and `unlock` the counts are as before |
| AG14 | `ag14_audit` (sim), `ag14_the_last_rows_of_an_agent` (core) | every changing method of the node that an agent can have, by an agent with every capability and by the owner, with texts, names, notes, petnames and URIs that occur nowhere else: the rows are those of ADR-015 §8, with actor, action, outcome and the keys of `detail` as listed in the test; none of those strings, no token and no whole npub is in `audit_log`; what only reads leaves none. 100 equal refusals within 10 s: at most two rows, whose counts add up to 100. A rejected request leaves a row with its id alone. Of 10 050 rows of one agent the last 10 000 are left, and those of the owner and of another agent are all there |
| AG15 | `ag15_row_before_the_action` (sim) | while a call's job runs its row says `failed`, `interrupted`; after it the outcome; when the job panics the row stays. When the row cannot be written (the database at its page limit) the call answers `storage`, the job never ran, no message is made |
| AG16 | `ag16_idle_lock` (daemon), `ag16_the_lock_does_not_wait_for_an_agent` (unit) | key-file profile with `lock_timeout_s` 5: one agent asks for its contacts five times a second, another waits in `wait_events`; the profile locks 5 … 15 s after the owner's last call. On a profile with 1 s, an agent's call waiting behind a job of 4 s does not hold the lock off: the lock begins while the call waits. NU5 and NU9 as they are |
| AG17 | `ag17_agent_socket_path` (daemon) | `inimd` does not start and makes nothing. Status 2: a relative path; the group without the socket. Status 1: a path in the profile directory; a directory that holds the profile directory, is missing, is reached by a link or by `..`, is writable by the group or by others, belongs to another user; **one that lies in a directory writable by the group or by others, or in one of another user**; a path longer than a socket may have; a group that does not exist; an ordinary file at the path, which is unchanged afterwards; a socket somebody answers on. A second `inimd` of the same profile with the same options: status 3, and the socket of the first goes on. A dead socket is replaced. The socket has mode 0600; with `--agent-socket-group` 0660 and that group; after `shutdown` it is gone. Without the option there is no second socket. The directories of another user are made as root or with `sudo` |
| AG18 | `ag18_another_user` (daemon) | a program with uid 65534 and the socket's group: `hello` with an agent token and a call work, and the log names its uid; the owner token is `unauthorized`; without the group the system refuses the connection, as it does at the owner's socket. The report says `AG18 another user: ok`; without root and `sudo -n` the test prints `AG18 SKIPPED`, the line is missing, and the evidence check fails |
| AG19 | `ag19_connections` (daemon) | the ninth connection of a token gets `rate_limited` and its end. With 32 connections of agents at the owner's socket and 40 silent ones at the agent socket, the owner's `info` answers within 5 s. A connection that says nothing is closed after 10 … 15 s, at both sockets, and then an agent gets in |
| AG20 | `ag20_error_numbers` (ipc) | every name in `ERROR_CODES` but the five of JSON-RPC has a number outside −32768 … −32000; `locked` −31002, `access_revoked` −31020, `permission_denied` −31022; no name has changed |
| AG21 | `ag21_cli` (cli) | `inim agents create` with each option, `list`, `grant`, `revoke`, `revoke --right`, `renew`, as text and as JSON. `create` says that rights do not hold back a program that can read this user's files, and with `search` that it lets in who waits. The token file is made with 0600 and not overwritten, and then the token is not printed; when no token is made no file is left; without `--token-file` it is printed once. `inim --token-file F contacts list` and `messages` work as that agent, at the owner's and with `--socket` at the agent socket, there without a profile; from the environment as well. A token file others can read, the owner token in such a file, `--socket` without a token file, and `agents` or `daemon` as an agent are refused. A refusal: exit status 1 and the missing capability in the text |
| AG22 | `ag22_existing_profile` (core) | a profile left by each earlier migration, with a row in each of its tables, opens: the three new tables are there and empty, every other table has the rows it had, also after it is opened a second time. Row P1 (names clear of the engine's) as it is |
| AG23 | `ag23_memory_is_closed` (daemon) | a program of the daemon's own user, not root, cannot open `mem`, `environ`, `maps` and a file below `root` in `/proc/<pid of inimd>`; of another process of that user it can |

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
| M12 | rights read once, when the wait begins | AG9 |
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
| M23 | what lies above the directory is not checked | AG17 |
| M24 | the daemon's memory can be read | AG23 |
| M25 | messages between the nodes are in an agent's `messages.list` | AG5 |
| M26 | messages between the nodes are reported to agents | AG9 |
| M27 | of two present conversations the first is taken | AG7 |
| M28 | an npub names the former conversation as well | AG7 |
| M29 | agents may take every invitation | AG13 |
| M30 | a person whose search is refused is not counted | AG13 |
| M31 | an event loses the id of what it is about | AG9 |
| M32 | another's open search is replaced | AG11 |
| M33 | a link asked again by the owner stays the agent's | AG11 |
| M34 | a connection that does not read outlives its token | AG8 |
| M35 | a directory that holds the profile is taken | AG17 |
| M36 | a connection that says nothing stays | AG19 |
| M37 | the npub of a rejected request in `detail` | AG14 |
| M38 | the rights stay in memory after the lock | AG3 |

## P6.2 … P6.6

Written before the first CI run of each patch. What each has to show is in
[p6-plan.md](p6-plan.md) §3 and ADR-015 §9 … §13.
