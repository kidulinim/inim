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
| AG7 | `ag7_contact_added_again`, `ag7_two_present_conversations` (sim) | Bob comes back in both ways: both had removed each other; or he removed Alice and asks again, and she accepts. **Between her yes and the new conversation** an npub names none: `no_conversation` for the owner, for an agent that may send to all, and for a right; nothing goes into the former one. After it, an agent with `read` and `send` for the former conversation: sending by npub, by the new and by the former id is refused, reading the new one too; reading the former one works, `contacts.list` shows it that one alone; `agents.list` calls both rights `former`. One that may send to all is refused by the former id (`refused`, `conversation_closed`). A right given with the npub is for the new conversation, and there it works. For the owner `send_message` by npub goes to the new conversation, at both ends. **A group with Bob and Carol from which Carol was removed:** by Bob's npub `ambiguous_conversation` for the owner, for an agent that may send to all, and for a right; an agent with a right for one of the two is refused as anywhere outside it; by its id each works, and a right can be given. (So until the node keeps which conversation is a contact's own, plan §5; from then on the npub names that one, for all of them). **2026-12-28, owner decision:** the refusal is called `conversation_closed`, before the API is frozen; until P6.4 it was `former_conversation`. |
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

## P6.2a — a text once and only once, a text taken back

Written 2026-12-25 with the patch, before the first CI run. Decision:
[ADR-015](../adr/ADR-015-agent-api.md) §11; design: [p6-plan.md](p6-plan.md)
§8.

**Where the tests are**

| Tests | What they run |
|---|---|
| `crates/inimd/src/texts/tests.rs` (**sim**) | the owner's and the agents' calls on the node's thread, as in P6.1; what these rows and AG5 … AG15 share is in `src/world.rs` |
| `crates/inimd/tests/texts.rs` (**daemon**) | `inimd` as a process **on a profile that has a conversation**: that one is made on the simulated network, then `inimd` runs on the profile, attached to sockets where nothing listens, and in the end the simulated network carries what `inimd` left there, and Bob is asked what he got. `inim` against the same `inimd` |
| `crates/inim-core/tests/texts.rs`, `tests/agents.rs` (**core**) | what is kept in the database; the migration |
| `crates/inim-ipc`, unit tests (**ipc**) | method table, numbers |

"The call again" is `send_message` with the same text, conversation and key.
Rows of the simulated network are run by the owner and by an agent, unless
they say otherwise. To make a text wait there, a change of the group is put
before it that Bob, who is away, has to take first.

| Row | Test | Pass criterion |
|---|---|---|
| ON1 | `on1_same_key_one_message`, `on1_one_word` (sim) | the owner and two agents send Bob the same text with the same key: three messages, for a key is its caller's own. The first answer has exactly `app_event_id`, `group`, `state` (`queued`), `repeated` (`false`) and `delivery`. The call again, 12 times in a row, by npub, by the group id, that in capitals or with spaces around it: the same fields, the first id, `repeated` `true`, `queued` or `sent`; once Bob has it `delivered`, in `delivery` too, also after the node was started anew. At both ends the text is there three times. For several recipients `state` is one word, as in the table of the test: how far it got where it got least far; `failed` when it is on its way to nobody and somebody does not get it; `withdrawn` |
| ON2 | `on2_another_request_with_the_same_key` (sim), `ag20_error_numbers` (ipc) | the key with another text to Bob, by npub or id, with the same text and a space, or with the same text to Carol or to the group of three: `idempotency_conflict` (−31023), nothing is sent, and the call again answers as before. An agent that may write to Bob alone hears for any other conversation, for a stranger and for an unknown id the same bytes with the used key, with a new key and without one: refused, `needs` `send`. Without the right it does not hear of its own text either, also when it still may write to somebody else |
| ON3 | `on3_a_crash_at_every_step` (sim), `on3_killed_while_sending` (daemon) | the node dies at each of the four points it passes while a text of several datagrams is sent (stored; encrypted, not frozen; frozen, not sent; between two datagrams): the call again finds the message, and it arrives. When only the key was written, and the node never got the text: the call again sends it, as a new message, and nothing is left of the first try. **`inimd` is killed (`SIGKILL`) while it answers, each time a bit later, until 24 calls had no answer**, every second one an agent's; it is started and the call made again: every call is answered, a text whose first call was answered has the first id, no two texts have one id, and at the end Alice and Bob have each text once; the audit log names every text of the agent, also when the row of its first call is `interrupted`. The report says how many of the 24 had been stored |
| ON4 | `on4_refused_or_stored` (sim) | a text the node refuses (`access_revoked`) leaves no row, neither of the key nor of its author, with and without a key; the key works for another text to somebody else. When the node fails after it stored the text (a trigger in its database): the answer is `queued`, the message goes after a restart, once, and the call again has its id |
| ON5 | `on5_equal_texts` (sim) | two equal texts in the same second without a key, and two with two keys, from the owner and from an agent, to Bob and to the group of three: 16 messages with 16 ids, and every member has all it should have. Every text has one tag, `salt`, with 16 hex digits, and no two have the same |
| ON6 | `on6_a_key_ends` (sim), `on6_seven_days_to_the_second` (core) | a key is known for seven days less a second, and not after seven days: then the same call sends anew, and the old row is gone. With every text up to 100 ended keys go. Who wrote a text is not forgotten with the key |
| ON7 | `on7_withdraw` (sim) | a text Bob has: `gone` `false`, `has` names him, `state` `delivered`; he keeps it. One that left for him while he is away: `maybe` names him, `withdrawn`; the same when it is asked twice; the call again says `withdrawn`; when he is back he does not get it. In the group of three: `has` names Carol, `maybe` Bob, `withdrawn`. After the group has moved on: refused, `already_sent`, and the text arrives. One that waits: `gone`, it is no longer in Alice's list and Bob never gets it; asked again: `not_found`. `not_found` too: an id of another conversation, an unknown id, a text of Bob's, a message of the nodes (kind 30078). An id that is not 64 hex digits: `invalid_params` |
| ON8 | `on8_a_withdrawn_key_is_spent` (sim), `on8_killed_while_taking_back` (daemon) | after a text is `gone` its key answers `withdrawn` with its id, with the same text and with another one, and sends nothing; for another conversation it is a conflict; no hash of the text and no row of its author is left. The same when `inimd` died after the node had forgotten the text and before the hash was removed: the next call removes it. **`inimd` is killed while it takes a waiting text back, each time a bit later, until 24 calls had no answer:** the call again with the text's key has its id, `queued` or `withdrawn`, never a new message; asked again the text is taken back; Bob gets none of them, and everything else |
| ON9 | `on9_an_agents_own` (sim) | an agent takes back its texts, with and without a key, also after the node was started anew. Another agent with the same rights, an unknown id and a text of the owner's: the same bytes, `not_found`, and the text goes. Outside of its right and with `read` alone it is refused, `needs` `send`; so is its own text when the right is gone. The owner takes back an agent's |
| ON10 | `on10_limits_and_audit` (sim), `on10_what_is_kept_of_a_text` (core), `ag14_audit` (sim) | an agent with two texts a minute: 30 calls again, a conflict and a withdrawal are no texts; the third text is `rate_limited` and its key free, a minute later it is sent. Two withdrawals a minute, the third is `rate_limited`. In the audit log the first call again has a row with `repeated`, the other 29 have none; a withdrawal has `gone` and the numbers of `maybe` and `has`; there is no row for the conflict, none of the owner's calls, no key and no text. In the two new tables there is nothing of a text but the hash over a domain string and the text, with an agent that is none no row at all |
| ON11 | `on11_form` (sim) | a key has 1 … 128 characters, of any script, none a control character: else `invalid_params`. A key `inim` makes is 32 hex digits, 100 of them all different |
| ON12 | `on12_cli`, `on12_no_answer` (daemon) | `inim send` twice: two messages; with `--idempotency-key` twice: one, and the second says `sent before`; as JSON too; with another text: exit status 1. `inim messages --ids` shows each id once, without `--ids` none. `inim withdraw` says who may have the text (one that left for Bob while he was away), or that nobody has it (since P5.5 also of one written while there is no router); that as JSON too; again: exit status 1, `no such message`. When the text may have gone, because `inimd` died before it answered or answers `node_failed` or `storage`, `inim send` ends with status 1 and names the key it had used; when it is refused, not |
| ON13 | `on13_existing_profile` (core), `ag22_existing_profile` (core) | a profile left by each earlier migration, with a row in each of its tables, opens: the two new tables are there and empty, every other table has the rows it had, also when it is opened a second time. Row P1 as it is |
| ON14 | `on14_added_again`, `on14_met_in_a_group` (sim), `on14_contacts_list` (cli) | the owner and an agent, whose rights are for this one conversation, each have a text with Bob, by his npub; he removes Alice; a second text of each leaves and does not arrive, a third waits behind a change of the group. He asks again and she accepts. **Between her yes and the new conversation, and when it is there:** the call again, by npub and by the former id, has the first id and the former conversation: `delivered` for the text he has, `failed` with `conversation_closed` for the others. A new text by the former id: `refused`, `conversation_closed`, no row is left of it; its key then sends by npub, into the new one. `contacts.list` has for the owner, and for an agent that may read all, `conversation` (`null`, then the new one), `former` (the former one) and all of them in `conversations`; for the agent with rights for the former one that one alone, `conversation` `null`; for one with rights for the new one that one alone and `former` empty. Taken back: the one that waited is `gone`, and the call again says `withdrawn`; of the one that had left `maybe` names Bob, and it is `withdrawn` too, though it had failed before (since P5.5). Bob gets the first texts in the former conversation, the new one in the new, and nothing else. **A group with Bob and Carol from which Carol was removed before all this** is in `conversations`, for who may read all, and never `conversation` or `former`; the owner and an agent that may send to all write there as before, by its id; a key used there is a conflict by Bob's npub, and by that id it is known. **Somebody met in a group and never added:** when the two are alone in one group her npub names it, for the owner, for an agent that may send to all, and for a right; when in two, `ambiguous_conversation` with both ids, and no right is given; by its id each works, and a key used before keeps its conversation. `inim contacts list` shows the former conversation and its id |

**Rows of P6.1 that see the patch:** AG4 (`messages.withdraw` in the table:
`send`), AG14 (the withdrawal among the calls), AG20 (one name more). Their
criteria stay. AG5 … AG15 go through the same jobs as before; those for texts
are in `texts.rs` now. **AG7:** the node keeps which conversation is a
contact's own (P5.2b), so what its criterion says for that case holds: of the
two groups with Bob his npub names that one, for the owner, for an agent that
may send to all, for a right, and for the agent with a right for it; two groups
that nothing tells apart are in row ON14. The reason an agent hears stays
`former_conversation` until P6.4, and is `conversation_closed` from then on
(2026-12-28, owner decision). **AG9:** `message.invalidated` and
`message.restored` name their conversation, so `read` for one conversation
shows those of that one, as ADR-015 §4 has it.

**To be broken on purpose** before the delivery, as in P6.1:

| # | Broken | Row |
|---|---|---|
| M39 | the key is not looked up | ON1 |
| M40 | the owner's and the agents' keys are one | ON1 |
| M41 | a repetition always says `queued` | ON1 |
| M42 | the npub does not name the conversation of a key | ON1 |
| M43 | the text is not compared | ON2 |
| M44 | the conversation is not compared | ON2 |
| M45 | a repetition is answered without the right | ON2 |
| M46 | the conflict is answered before the right is looked at | ON2 |
| M47 | the key is written down after the node has the text | ON3 |
| M48 | a key without its message is taken for sent | ON3 |
| M49 | a refused text leaves its rows | ON4 |
| M50 | a failure after the text was stored is an error, and frees the key | ON4 |
| M51 | no `salt` | ON5 |
| M52 | keys do not end | ON6 |
| M53 | who wrote a text goes with the key | ON6 |
| M54 | a message of the nodes can be taken back | ON7 |
| M55 | the key is not marked before the text is taken back | ON8 |
| M56 | the hash stays when the text is gone | ON8 |
| M57 | whoever may send takes back anybody's text | ON9 |
| M58 | who wrote it is written down only with a key | ON9 |
| M59 | a repetition counts as a text | ON10 |
| M60 | the key in `detail` | ON10 |
| M61 | the row does not say that it is a repetition | ON10 |
| M62 | a key may have any length | ON11 |
| M63 | `inim send` makes no key | ON12 |
| M64 | `inim send` does not name its key | ON12 |
| M65 | every repetition has a row | ON10 |
| M66 | withdrawals have no limit | ON10 |
| M67 | a repetition has no row at all | ON3 |
| M68 | an npub names a conversation by its members, and not the one the node keeps | AG7 |
| M69 | an agent is told which conversation is the new one | ON14 |
| M70 | an agent is told of a former one it may not read | ON14 |
| M71 | a key used in another group of the two is found by the npub | ON14 |
| M72 | the call again by npub goes by the present conversation | ON14 |
| M73 | the rights for a former conversation are shown as active | AG7 |
| M74 | `conversation` in `contacts.list` is any group of the two | ON14 |
| M75 | of two groups with somebody who was never added the first is taken (M27 until now) | ON14 |

## P6.2b — events that last

Written 2026-12-25 with the patch, before the first CI run. Decision:
[ADR-015](../adr/ADR-015-agent-api.md) §10; design: [p6-plan.md](p6-plan.md)
§9.

**Where the tests are**

| Tests | What they run |
|---|---|
| `crates/inimd/src/events/tests.rs` (**sim**) | `wait_events` of the owner and of agents on a profile whose node is on the simulated network: the node writes into the very database `inimd` reads, with the rows `inimd` gives it |
| `crates/inimd/tests/events.rs` (**daemon**) | `inimd` as a process on a profile that has a conversation, as in P6.2a's `texts.rs`; `inim` against the same `inimd` |
| `crates/inim-core/tests/events.rs`, `agents.rs` (**core**) | how a run ended, what is kept and what is dropped; the migration |

"A program goes on" is: it calls `wait_events` with `run` and `next` of its
last answer.

| Row | Test | Pass criterion |
|---|---|---|
| EL1 | `el1_the_numbers_go_on` (daemon) | over a lock and an unlock, over `shutdown` and a new start, over `SIGKILL` and a new start: the same `run` (16 hex digits), `reset` and `gap` `false`; a program that goes on gets what came after, and who reads from 0 gets the whole list, each number once and growing. An event has `id`, `at` (ms, within the time the call took) and `type`. Another profile has another `run` |
| EL2 | `el2_killed` (daemon), `el2_how_a_run_ended` (core) | **`inimd` is killed (`SIGKILL`) while it takes texts back and gives up searches, each time a bit later, until 24 calls had no answer**, and started again each time; a program with the owner's token and one with an agent's go on all the while, over the lost connections. In the end each has what who reads from 0 has: the owner's all, the agent's what it may see; no number twice, none missing, all growing. What the events say last of each text is what `send_message` with its key says of it. One `resync` for every kill, before the `node.started` after it; none after a clean stop, a lock, the first start. The report says how many texts had been taken back by a call without an answer |
| EL3 | `el3_after_any_crash` (sim) | Alice's node dies at each of nine points while she receives and sends (those of EV2 of Phase 5): after each start the owner and an agent that may read and send go on: every message that came has one `message` event with its `group` and id, and the last word on each of hers is what the node has stored |
| EL4 | `el4_as_it_was_told` (sim) | what the node tells in the course of AG9 (a group being founded, enrollments, a search, a removal, a link, invitations that run out), at least 12 types: read from the log each is what `event_json` makes of it, with `id` and `at`, in the order it was told; the column `conversation` is its `group` |
| EL5 | `el5_thirty_days` (core), `el5_gap` (sim) | an event is kept for 30 days less a millisecond, and not after 30 days; of 100 001 the oldest goes; 1000 go at a time, and no younger one before an older one; when all are gone the next number is higher than any before. `gap` is `true` for a cursor with dropped events after it, at once, also when no event is left, and once: the answer's `next` is past them; it is `false` for the last dropped number and for any later one |
| EL6 | `el6_a_refused_request`, `el6_a_deleted_conversation` (sim) | Bob and Carol ask by one invitation; an agent that decides sees both `enrollment.request`; Bob is refused: his event is gone from the database and from every answer, his npub is in no row; Carol's stays. A program whose cursor is his event's number goes on: no `gap`, no `reset`, and it gets what comes next. When the profile is locked right after a refusal, who had heard everything else gets `node.stopped`. **All events of one conversation taken out**, at the beginning, in the middle and at the end of the log, as the node will when it deletes one: from every place, for the owner and for an agent, no `gap`, no `reset`, and of the others each once; when some of these are dropped for their age, `gap` for the places before them and for no other |
| EL7 | `el7_another_log` (sim) | with another `run`, or with a number higher than the log ever gave: `reset` `true` and the events from the first one, for the owner and for an agent (what it may see). The right `run` with the right number, and a number without a `run`: `reset` `false` |
| EL8 | `el8_while_locked` (daemon), `el8_locked_when_it_is_told` (unit) | a call that waits with the last number is answered within 2 s of `lock` with `node.stopped`, its reason and the next number. While the profile is locked: with that number it waits its time out and gets nothing, `next` as it was; one that waits when the profile is unlocked gets `node.started`; an older number, a higher one, another `run`, `last` 5: `locked`; `last` 0 the end. An agent gets `locked` each time. An `inimd` that starts locked: `locked` too. Whoever hears that the node stopped finds the profile locked: over 12 locks somebody who looks without a pause never finds an open profile whose log ends with it |
| EL9 | `el9_the_last` (sim) | `last` 0: no events, `next` the end; an event after it is the first that who goes on gets. `last` 3: the last three the caller may see, the oldest first, for the owner and for an agent with 600 hidden ones after its own; `next` the end. More than there are: all. With `since`, `run` or `limit`, or 1001: `invalid_params` |
| EL10 | `el10_read_the_lists_again` (daemon), `el10_once_a_minute` (unit) | an event cannot be written (a trigger in the database): the call that caused it answers as ever, and `resync` is there within 5 s; a second loss within the minute has its `resync` when the minute is over, and one for both. A step of the node that failed is the same. When not even `node.stopped` can be written, everybody hears `locked` while the profile is locked, whatever the place, and the next run begins with `resync` |
| EL11 | `el11_a_long_way_back` (sim) | an agent with 100 000 events after its cursor that it may not see: one call passes them all within 30 s and gets the one it may see behind them; meanwhile the core's lock is free for others at least 100 times. The time counts as its time on the node's thread: with 5 s used up the next call is `rate_limited`, the owner's is not |
| EL12 | `el12_cli` (daemon), `el12_no_answer_from_one_that_ends` (unit) | `inim events` shows the last 50 with number and time, `--last 2` two, `--since N` those after; as JSON with `run` and `next`, and with `--run` of another profile `reset`. `--wait 30` ends with the first event. `--follow` prints each event once and in order over a lock, an unlock, a kill and a new start of `inimd`, and says on stderr what it waits for; with an agent's token too; a token that is not known ends it with status 1. What `inimd` has not begun with when it ends gets no answer: the connection ends with it (2026-12-29) |
| EL13 | `el13_existing_profile` (core), `ag22_existing_profile`, `on13_existing_profile` (core) | a profile left by each earlier migration, with a row in each of its tables, opens: the log has an id, nothing dropped, no run under way; the events of a profile that has some keep their numbers; every other table has the rows it had, also when it is opened a second time. Row P1 as it is |
| EL14 | `el14_a_node_that_cannot_run` (daemon), `el2_how_a_run_ended` (core) | the engine's database is not one: 30 calls that need the node answer `node_failed`, each starting it anew, and the log has `node.failed`, `resync`, `node.failed` of it and no more; with the database back the next call is answered, and `node.started` comes next |

**Rows of earlier patches that see the patch:** AG9: `resync` is one more type
that every token sees; the events of its real node are in the database now, the
criterion stays. AG3: as it is. **NE4 and NU4 of Phase 4 are amended with this
patch** (owner decision 2026-12-25; the old texts and the reason:
[p4-test-matrix.md](p4-test-matrix.md), "Amendment of NE4 and NU4"): NE4 wanted
the cursor of before a restart to be `reset`, now it holds, on the stand as in
EL1; NU4's window was that of the log in memory, now it is that of EL5. NU5
reads `node.stopped` while the profile is locked, as before (EL8).

**To be broken on purpose** before the delivery, as in P6.1:

| # | Broken | Row |
|---|---|---|
| M76 | the log has another id after each start | EL1; NE4 on the stand |
| M77 | the node gets no rows to write | EL2 |
| M78 | `message.delivery` is not kept | EL3 |
| M79 | no `resync` after a kill | EL2 |
| M80 | a `resync` at every start | EL2 |
| M81 | the row names no conversation | EL4 |
| M82 | an event a day older than 30 days stays | EL5 |
| M83 | what was dropped is not remembered | EL5 |
| M84 | `gap` is any gap in the numbers | EL6 |
| M85 | `gap` is told again and again | EL5 |
| M86 | another `run` is not noticed | EL7 |
| M87 | a number the log never gave waits | EL7 |
| M88 | `node.stopped` is told to who is behind | EL8 |
| M89 | an empty answer to who is behind while the profile is locked | EL8 |
| M90 | `last` counts hidden events | EL9 |
| M91 | a lost event is passed over in silence | EL10 |
| M92 | a `resync` for every lost event | EL10 |
| M93 | all is read with one hold of the core's lock | EL11 |
| M94 | an agent's reading is not counted | EL11 |
| M95 | `inim events --follow` ends with `inimd` | EL12 |
| M96 | `resync` is hidden from agents | AG9 |
| M97 | a step of the node that failed is passed over in silence | EL10 |
| M98 | what is owed when the node stops is forgotten | EL10 |
| M99 | `gap` is told only with the next event | EL5 |
| M100 | `next` is the end of the log, not of the answer | EL3 |
| M101 | every start that fails is an event | EL14 |
| M102 | `resync` at every start until one succeeds | EL14 |
| M103 | who had heard everything before a refusal is taken for one that is behind | EL6 |
| M104 | that the node stopped is told before the profile is locked | EL8 |
| M105 | a place beyond the end of the log waits while the profile is locked | EL8 |
| M106 | where the log ended is told though its last event is not written | EL10 |

## P6.3 … P6.7

Written before the first CI run of each patch. What P6.6 has to show is in
[p6-plan.md](p6-plan.md) §3.

## P6.3a — approvals: what an agent may do after a yes

Written 2026-12-25 with the patch, before the first CI run. Decision:
[ADR-015](../adr/ADR-015-agent-api.md) §9; design: [p6-plan.md](p6-plan.md)
§10.

**Where the tests are**

| Tests | What they run |
|---|---|
| `crates/inimd/src/approvals/tests.rs` (**sim**) | the agent's calls and the decisions on the node's thread, as in P6.1 |
| `crates/inimd/tests/approvals.rs` (**daemon**) | `inimd` as a process on a profile that has a conversation, as in P6.2a, and `inim` against it |
| `crates/inim-core/tests/approvals.rs`, `tests/agents.rs` (**core**) | what is kept in the database; the migration |
| `crates/inim-ipc`, unit tests (**ipc**), `crates/inim-cli`, unit tests | which calls wait; what `inim` shows |

"Waits" means: the answer is `needs_approval` with the number of the approval,
its end in 7 days and `repeated` `false`. A right "asks" when it was given with
`ask`.

| Row | Test | Pass criterion |
|---|---|---|
| AP1 | `ap1_what_waits` (ipc), `ap1_nothing_happens_before_the_yes` (sim) | the table of what waits, written once more: 13 methods, the export among them; every other one does not. An agent whose six rights ask: each of the 12 calls that change something waits; an hour later the owner's contacts, blocked, invitations, searches, links, requests, offers, settings and messages are what they were, and Bob has nothing. What only reads answers the same bytes as to the owner. With `send` for Bob outright and for all asking, a text to Bob is sent at once, one to Carol waits. Without the right a call is refused as before; a right that asks reaches no further than its conversation |
| AP2 | `ap2_a_yes` (sim) | the owner and an agent with `approvals.resolve` take turns: each of the 12 calls runs, `done`; Bob has the text once, the contact its petname, and so on. A second decision, yes or no: `refused`, `not_waiting`. What came of it is the agent's own: it finds the link of its invitation in `invite.state` as long as somebody can use it, and Dave can; it takes back the invitation, the search and the text at once |
| AP3 | `ap3_a_no` (sim), `ap3_what_is_left` (core) | after a no, or when the agent has taken it back, the text is in no table; nothing was sent or made; no other decision is taken. The call again with its key, whatever text comes with it: `rejected`, and nobody is asked; with a new key it waits. In the database: whatever the end, the parameters are gone, and there is one end |
| AP4 | `ap4_only_while_the_right_stands` (sim) | between the question and the yes the token was revoked or has ended, the right was revoked or has ended: the yes is `refused`, the state `expired` with `token_ended` or `right_ended`, the text is in no table; what waits for another right of the agent still waits. The agents hold six invitations: `failed`, `invitations_full`. Bob was removed and has come back: nothing goes into the new conversation, `conversation_closed` for a right for all, `right_ended` for one that was for the former one. **2026-12-28, owner decision:** the refusal is called `conversation_closed`, before the API is frozen; until P6.4 it was `former_conversation`. |
| AP5 | `ap5_a_crash_in_a_yes` (sim), `ap5_killed_at_a_yes` (daemon) | Alice's node dies at each of the four points a text of several datagrams passes, while the yes is carried out: after the next start the state is `done`, that is told once, the key names the message, Bob has the text once. Cut off before the node had the text: it goes. Any other call cut off: `unsure`, `interrupted`, told once to the owner and the agent, and nothing is made. **`inimd` is killed (`SIGKILL`) while it answers a yes, each time a bit later, until 24 calls had no answer**, every third for an invitation, the texts with a key and without one: afterwards the state is `open`, and the yes is given again, or `done`, or for an invitation `unsure`; no text is there twice, none is missing, at most one invitation is made for each; each has one end in the log of events |
| AP6 | `ap6_who_decides` (sim) | an agent with `approvals.resolve` decides about another's call, not about its own (`refused`, `own_request`) and not about an export; without that right it is refused. For another's call, an export and a number that does not exist, whoever may not know of it gets the same bytes, `not_found`. The agent's list has its own calls, that of who decides all but exports, the owner's all. Only who asked takes a call back. An id that is none: `invalid_params` |
| AP7 | `ap7_one_list` (sim) | a transport offer, a request by an invitation, one by a public link and two calls are in one list, for the owner and for an agent with `approvals.resolve`; names, notes and calls are `untrusted`; a call shows its text, its conversation and who made it. `approvals.state` shows each as the list does. Yes and no do what `requests.*` and `offers.*` do; then the row is gone, and of who was refused there is nothing in the log of events and the audit log (AC-T-30) |
| AP8 | `ap8_who_hears` (sim), `ap8_with_the_state` (core) | `approval.required` and `approval.resolved` have the ids, the agent, the method, and no text; the owner gets all, who decides all but those of exports, the agent the ends of its own, another agent none. They go with their conversation. `enrollment.request` carries the id that `approvals.resolve` takes. In the database state and event are written both or neither |
| AP9 | `ap9_an_end` (sim), `ap9_to_the_second` (core) | 7 days less a second a call can be decided, after 7 days not; ten minutes for the yes to an export. Then it is `expired`, `too_late`, that is told, and the text is in no table; what became of it is known for 7 days. A number is never given twice |
| AP10 | `ap10_counted_once` (sim), `ap10_how_many_wait` (core) | with 2 texts a minute the third is `rate_limited` when it is asked, and two yes in that minute both run; the same for ten people an hour. The 17th call of an agent, and the 65th of all: `refused`, `approvals_full`; a decision makes room |
| AP11 | `ap11_export` (sim) | without the right refused, `needs` `identity.export`; without `confirm` `confirmation_required`; else the error `approval_required` with the number, the same when it is asked again. After the owner's yes one export gives the `nsec`; the next one asks anew, as one more than ten minutes later does. The `nsec` is in none of the tables of approvals, events, audit and rights; the audit log has the one export |
| AP12 | `ap12_asked_again` (sim) | a text again with its key, by npub or group id: the same approval, `repeated`, no row in the audit log; another text with that key: `idempotency_conflict`; after the yes the key names the message. Two texts without a key are two. Any other call is the same as long as it waits, whatever the order of its fields, and a new one afterwards |
| AP13 | `ap13_audit` (sim), `ag14_audit` (sim) | the question, the decision and the call each have a row, with actor, action, outcome and exactly the facts listed in the test; no text, key or petname |
| AP14 | `ap14_cli` (daemon) | `inim agents create --ask-send --ask` shows the rights that ask and warns of the export; `inim send` says that the text waits and how to look; `inim approvals list`, `show`, `accept`, `reject`, `list --all` for the owner, `show` and `withdraw` for the agent, control characters written out; the export: status 1 with the number, after the yes the `nsec`, then status 1 again |
| AP15 | `ap15_existing_profile` (core), `ag22_existing_profile`, `on13_existing_profile`, `el13_existing_profile` (core) | a profile left by each earlier migration, with a row in each of its tables, opens: no right asks, nothing waits, every other table has the rows it had, also when it is opened a second time. Row P1 as it is |
| AP16 | `ap16_form` (daemon), `ag4_closed_by_default` (daemon) | `ask` with `read` or `approvals.resolve`, `identity.export` without it: `invalid_params`, and no token is made. `agents.create`, `agents.grant`, `agents.list` and the agent's `info` show which right asks, `describe` which method waits. A right that asks opens the methods the right opens, and no other. The audit log and the lock need no yes |
| AP17 | `ap17_over_a_restart` (daemon) | what waits is the same after a lock and an unlock, a stop, a `SIGKILL`; while the profile is locked nothing is listed or decided. When the owner takes the right away, the agent's `wait_events`, which waits for a minute, is answered within 20 s with the end of that call, and what waits for its other right still waits; when the token is revoked that ends too |
| AP18 | `ap18_long_calls`, `ap18_the_last_hundred` (sim), `ap18_how_many_are_known`, `ap18_with_the_conversation` (core), `ap18_a_part_says_so` (`inim`) | 64 texts of 30 000 control characters wait: the answer of `approvals.list` is shorter than a quarter of a line that `inim` reads, each row has the first 500 characters and `cut`; `approvals.state` has the whole text, and the yes sends the whole text. 500 characters are shown whole. A text the node would refuse for its length is refused at once, with the same words with and without a right that asks (`frame_too_large`), and so is another call that is too long (`text_too_long`): nothing waits. With `settled` there are the last 100 calls that are over; an agent has its own there, however many others there are. Of 261 calls of an agent that are over the last 256 are known, and what waits stays. With a conversation goes all that was asked for it, and nothing else. `inim approvals list` says under a part that it is one |

**Rows of P6.1 that see the patch:** AG1 (`identity.export` can be given now,
so that it asks; as it stands in the row, without that, it is refused still),
AG4 (four methods and a capability more, the export among the methods of a
capability), AG14, AG20 (one name more). Their criteria stay. EL4: two types
have a field more.

**To be broken on purpose** before the delivery, each in a copy of the tree;
the row named has to fail. The outcome goes into `p6-results.md`.

| # | Broken | Row |
|---|---|---|
| M107 | a right that asks lets the call through | AP1 |
| M108 | a text with such a right is sent at once | AP1 |
| M109 | reading waits as well | AP1 |
| M110 | taking back waits as well | AP2 |
| M111 | the conversation is looked up once more at the yes | AP4 |
| M112 | what waits in vain is not ended | AP4 |
| M113 | a second yes runs the call again | AP2 |
| M114 | an agent decides about its own call | AP6 |
| M115 | whoever decides sees exports | AP6 |
| M116 | another's call is told from one that is not there | AP6 |
| M117 | a call that was cut off is made again, whatever it was | AP5 |
| M118 | a text that was cut off is not sent | AP5 |
| M119 | a text without a key is kept without one | AP5 |
| M120 | the text stays after a no | AP3 |
| M121 | a refused key asks again | AP3 |
| M122 | the event is written after the state, apart | AP8 |
| M123 | the agent does not hear what became of its call | AP8 |
| M124 | who decides hears of an export | AP8 |
| M125 | nothing ends after 7 days | AP9 |
| M126 | what runs after a yes is counted again | AP10 |
| M127 | any number of calls may wait | AP10 |
| M128 | one yes is good for every export | AP11 |
| M129 | the same call asks twice | AP12 |
| M130 | the petname in the audit log | AP13 |
| M131 | the npub of a request refused through `approvals.resolve` in the audit log | AP7 |
| M132 | `inim` says of a text that waits that it was sent | AP14 |
| M133 | `identity.export` can be given outright | AP16 |
| M134 | what waits for a right outlasts it until somebody looks | AP17 |
| M135 | the list shows every call whole | AP18 |
| M136 | what became of a call is known without end | AP18 |
| M137 | a text waits that is too long to be sent | AP18 |
| M138 | the calls of others push an agent's own out of its list | AP18 |

## P6.3b — an agent with contacts of its own

Written 2026-12-25 and, with the rule of the first expert on whose a
conversation is, anew 2026-12-27, before the first CI run. Decision:
[ADR-015](../adr/ADR-015-agent-api.md) §4; design: [p6-plan.md](p6-plan.md)
§11.

| Tests | What they run |
|---|---|
| `crates/inimd/src/agent_gate/own.rs` (**sim**) | the calls of agents and of others at their own nodes, on the simulated network with its floodfills; after each step of Alice's node what its thread does |
| `crates/inim-core/tests/origins.rs`, `tests/agents.rs` (**core**) | what is decided out of the rows of the node; the migration |
| `crates/inimd/src/node_host.rs` (**thread**) | the node's thread itself, without a network |
| `crates/inimd/tests/own.rs` (**daemon**), `crates/inim-cli`, unit tests | `inimd` as a process and `inim` against it |

An agent "talks" with somebody when it writes to them and reads the
conversation, both by npub and by group id; it does not when all four calls are
`permission_denied`. "Alone" is an agent with `read` and `send` for `own`,
`invite.create`, `invite.accept`, `search` and `admin`. It is "told" when the
event `enrollment.met` is in the log for it, with the id it began with, once.

**Whose it is**, the cases the experts named (letters of the first, L of the
second), and where they are. "Both orders": with Bob, whose npub is smaller than
Alice's, and with Carol, whose is not; of the two one enrollment goes on in the
one and the other in the other, and the test sees to that.

| | Case | Whose | Row |
|---|---|---|---|
| A | waits at the owner's link, the agent looks for them | the owner's | OW2 |
| B, C | waits at the owner's invitation or link, the agent uses their invitation, both orders | the owner's | OW13 |
| D | the agent has used their invitation, then they come by the owner's link, both orders | the owner's | OW13 |
| E | waits in the box, the agent looks for them | the owner's | OW2 |
| F | waits at the agent's invitation, the owner looks for them, or uses their invitation | the owner's | OW14 |
| G | the agent looks for them, they answer | the agent's | OW1 |
| H | came by the agent's invitation or link, the owner let them in | the agent's | OW1 |
| I | after A they were removed, and the agent found them anew | the agent's | OW3 |
| J | a second agent's way in place of the owner's, in A and in F | the owner's | OW14 |
| K | a restart between the asking and the conversation, for A, C and G | as without one | OW16 |
| L | the agent looks for them, the owner uses their invitation, they answer the agent, both orders | the owner's | OW13 |
| | a contact asks to be added again at the owner's link, the owner removes it, the agent looks for it | the owner's | OW2 |
| | the agent and they look for each other's npub | the owner's | OW15 |
| | a contact of the owner's comes back by the agent's link | the owner's | OW12 |

| Row | Test | Pass criterion |
|---|---|---|
| OW1 | `ow1_what_comes_of_it` (sim) | two agents alone; the first invites Bob, uses Carol's invitation, finds Erin by a search; Dave comes by its public link and Grace by its invitation, and the owner lets them in; Heidi waits at its link when it looks for her. It talks with these six, `contacts.list` shows it these six, and it is told of none. The other talks with none of them, and neither with Frank, whom the owner added |
| OW2 | `ow2_waits_for_the_owner` (sim) | cases A, E and the contact that asks to be added again: `search.start` answers `accepted` and `own: false`; the agent talks with none of the three; nothing is under way any more |
| OW3 | `ow3_added_again`, `ow3_found_anew` (sim) | a contact the owner removed and added again, first by the agent and then by the owner, and the other way round: the agent talks with them only when it added them now; it reads the conversation it had, not the owner's, and writes into no former one. Case I |
| OW4 | `ow4_nothing_is_missed` (sim), `ow4_the_thread_looks` (thread) | an agent that reads the events after each second of an enrollment hears the same, one for one, as when it reads all at the end: `enrollment.established` once and every text of Bob's, none of Carol's; with Alice's node dying at each of three points of the enrollment as well. Whose a conversation is, is written down after a restart, before a call, and after a step that told something, without anybody asking |
| OW5 | `ow5_what_it_hears` (sim) | of a conversation of its own the agent gets the events that one with rights for that group id gets; of any other none. `enrollment.established` once, with `own: true`; of Dave, for whom it looked and who came by the owner's link, how its search went, and `enrollment.met`; another agent hears nothing of either |
| OW6 | `ow6_asking` (sim) | `send` for `own` that asks: a text to its contact waits, and goes after the yes; one to the owner's contact is refused, and nobody is asked |
| OW7 | `ow7_accepting_by_itself` (sim), `ag12_auto_accept` (sim) | `invite.create` with `auto_accept`: refused, `needs` `owner`, until the owner allows it; then Bob is a contact without a question. With a right that asks who decides sees `auto_accept`; when it was turned off meanwhile, the yes makes nothing: `expired`, `right_ended`. Without `auto_accept` the agent invites as before |
| OW8 | `ow8_given_and_taken` (sim) | `agents.list` shows what came of the agent, also without a right for it; given the rights, it talks; when they are revoked, no more |
| OW9 | `ow9_existing_profile` (core) | a profile left by each earlier migration, with a row in each table, opens; rights, also one that asks, one with an end and a revoked one, and what agents made are word for word what they were; the next right has the next number; `auto_accept` is off. The conversations there are are the owner's, also one whose lane names an agent's invitation; the contacts are the owner's, but not one that was removed |
| OW10 | `ow10_its_own_doing`, `ow10_another_way`, `ow10_asking`, `ow10_when_it_is_over`, `ow10_who_is_told`, `ow10_the_owners_contact`, `ow10_deleted_with_it` (core) | out of the rows: each kind of what an agent begins is its own alone, not with the wrong inviter, not if nobody wrote it down. Each of the six other ways, in each of its states, of the owner, of another agent and of the agent itself, over before the agent began, ended since, come at that time and later (312 cases): shared if it is another's and was open at some time meanwhile. Asked once more it stays shared; asked anew when it is over it is not. The row stays when the search is found and goes with the conversation or when nothing comes of it. Who is told, once for each thing begun. The owner's contacts. What is deleted with a conversation, in the transaction of the caller |
| OW11 | `ow11_cli` (daemon), `ow11_own_conversations` (`inim`) | `inim agents create --read own --send own`, `list` and `info` say `own`; the contact the owner has is not the agent's; `inim agents policy` shows and sets what is allowed, for the owner alone, over a restart, with a row in the audit log for each change; `list` shows with whom it talks |
| OW12 | `ow12_asks_again`, `ow12_who_removed_them` (sim), `ow12_a_contact_that_comes_back` (`inim`) | Bob, the owner's contact, and Carol, the agent's, have lost Alice and ask by the agent's link to be added again (`again`). An agent with `approvals.resolve` is refused `requests.accept` and `approvals.resolve`, `needs` `owner`, both in the audit log, and a no that blocks, `needs` `contacts.manage`; nothing has happened. After the owner's yes it talks with Carol and not with Bob. Its no is one. A stranger it lets in as before. A contact the owner removed or blocked and the agent brings again is its own; one the agent removed or blocked is not. `inim approvals list` says what a yes means |
| OW13 | `ow13_crossing` (sim), `ow13_whose_the_conversation_is` (`inim`) | cases B, C, D and L, each in both orders: the agent talks with none; it is told; `enrollment.state` and `search.list` say `own: false`; and in exactly one of the two orders the enrollment that went on is the agent's |
| OW14 | `ow14_somebody_else_asks` (sim) | cases F and J: neither agent talks with any of the four; the one they waited for is told, with the id of its invitation or link, and the one that asked has `own: false` in the answer |
| OW15 | `ow15_both_look` (sim) | the agent and Bob, then the agent and Carol, look for each other; both sides have read their boxes before either reaches the other: the agent does not talk, and is told |
| OW16 | `ow16_restarts` (sim) | case K: Alice's `inimd` and node end and start again after each call of the agent and 18 times more, until there are the conversations |

**Rows of earlier patches that see the patch:** AG12: as it is, for a profile
whose owner has allowed nothing. AG4: one method more, the owner's. AP2: who
made a public link is written down as well, so its test counts one more. AG9:
one type more, `enrollment.met`, for the agent it names; `group.rift` and
`group.mended` of Phase 5 patch 4 for who reads the group; how a contact came or
did not come by its search or its link the agent hears as it did by its
invitation; `enrollment.established` says `own`.

**To be broken on purpose** before the delivery:

| # | Broken | Row |
|---|---|---|
| M139 | what came of any agent is every agent's own | OW1 |
| M140 | who made a public link is not written down | OW1 |
| M141 | a way that is open when the agent asks is not looked for | OW10 |
| M142 | that the owner asks changes nothing of what agents have under way | OW14 |
| M143 | a way that is over counts, however long ago it ended | OW3 |
| M144 | it is decided anew each time | OW10 |
| M145 | the rights are looked at before the events are read | OW4 |
| M146 | new conversations are not looked for when events are read | OW4 |
| M147 | the agent is not told | OW13 |
| M148 | `send` for `own` never asks | OW6 |
| M149 | `auto_accept` is let through whatever the owner allows | OW7 |
| M150 | after a yes `auto_accept` is let through | OW7 |
| M151 | a right that asks asks no more after the migration | OW9 |
| M152 | the way of another agent does not count | OW14 |
| M153 | what the owner allows is forgotten with `inimd` | OW11 |
| M154 | a way counts only while it is open | OW10 |
| M155 | the row goes when the search is found | OW1 |
| M156 | a request in the box is no other way | OW10 |
| M157 | the answer to the agent's search counts as another way | OW1 |
| M158 | a contact that waits to be added again does not count | OW10 |
| M159 | the owner's contact that comes back is the agent's | OW12 |
| M160 | an agent says yes to a contact that comes back, by either method | OW12 |
| M161 | an agent's no blocks a contact without `contacts.manage` | OW12 |
| M162 | that an agent removed a contact counts as if the owner had | OW12 |
| M163 | that the owner removed a contact does not count | OW3 |
| M164 | the contacts from before are not the owner's | OW9 |
| M165 | the thread looks only when somebody calls | OW4 |
| M166 | asked once more, it is the agent's alone again | OW10 |
| M167 | who was met in a group is not the owner's contact | OW10 |
| M168 | what is under way is forgotten when `inimd` ends | OW16 |
| M169 | the texts of a deleted conversation keep their keys | OW10 |

## P6.4 — schema and freeze

Written 2026-12-28 with the patch, before the first CI run. Decision:
[ADR-015](../adr/ADR-015-agent-api.md) §12, §7; design:
[p6-plan.md](p6-plan.md) §12.

| Tests | What they run |
|---|---|
| `crates/inim-ipc`, unit tests (**ipc**) | the tables against the files, the types that read parameters, the guide |
| `crates/inim-core/tests/approvals.rs` (**core**) | how long what waits is |
| `crates/inim-node/tests/persistence.rs` (**node**) | one message by its id. What a page of messages is: row MP1 of [p5-test-matrix.md](p5-test-matrix.md) (P5.5) |
| `crates/inimd/src/reading/tests.rs`, `lists/tests.rs`, `texts/tests.rs`, `approvals/tests.rs`, `whole_api.rs`, `agents.rs`, `server.rs` (**sim**) | the methods on the node's thread, as in P6.1. Every answer and every event these tests get is held against the schema |
| `crates/inimd/tests/api.rs`, `tests/guide.rs`, `tests/agents.rs` (**daemon**) | `inimd` as a process on a profile that has a conversation, at its socket and over `inim agent`; the examples of the guide |
| `crates/inim-cli`, unit tests (**`inim`**) | what `inim describe` prints |

| Row | Test | Pass criterion |
|---|---|---|
| SF1 | `sf1_sf2_lines`, `sf1_no_id_in_the_log` (daemon), `sf1_once_a_minute` (sim) | 38 kinds of lines, each with the code of its answer and the `id` that goes back, byte for byte as it came (`1.50`, `1e2`, 23 digits, an escaped `é`): calls; an `id` that is null, a list, an object, true, longer than 256 bytes, or there twice; JSON that is no call (`invalid_request`, −32600), a batch among it; what is no JSON or not UTF-8 (`parse_error`, −32700); an unknown method, also one with a name of 100 000 letters, whose answer is short; parameters in a list. A call without an `id` gets no answer and is not carried out: after `lock` the profile is open. The log names its method and the agent, nothing else of the line, and a method there is not as `?`; at the agents' socket once a minute, whatever comes in. A line longer than 1 MiB is no call; at the socket it is the last one |
| SF2 | `sf1_sf2_lines` (daemon) | each of these lines, and a call of every method there is with a token without a right, gets over `inim agent` the same answer as at the socket, to the byte |
| SF3 | `sf3_the_version` (daemon) | `hello` without `api_version` and with 1 is let in, the owner and an agent; with 0, 2 and 10^12 the answer is `unsupported` and the connection ends |
| SF4 | `sf4_the_files`, `sf4_the_document_is_whole` (ipc) | `docs/api/openrpc.json` and `docs/api/v1.txt` are what the tables make; in the document, and in that of each method alone, every reference leads somewhere and no shape is there for nothing; every method says what it answers, every error, event and reason has words, no name is there twice, and no error that no method can answer |
| SF5 | `sf5_parameters`, `sf5_numbers` (ipc) | for each method: the parameters of the document are the ones the program reads, those that have to be given are, and one of another type or that is not known is refused. A number is whole and from 0 to 2^53 − 1; `1.0` and `1e3` are; a larger one is refused, but for `since` (row EL7) |
| SF6 | `sf6_the_check_finds_it`, `sf6_what_waits_is_described` (ipc), `sf6_every_answer`, `sf6_every_event` (sim), `sf6_sf8_the_life_of_a_profile` (daemon) | the check finds a field too many, too few and of another type, another word, an unknown event, error and reason. Every method is called and answers as described, and between them the answers have every field in the tables, not null; every event the node can make, by a match that names each, is as described, and has every field of its table. Every parameter of every call that can wait for a yes has a place in what `approvals.list` shows of it, but for `again`, which it leaves out (2026-12-29) |
| SF7 | `sf7_what_frozen_means` (ipc) | of version 1 nothing may go or change: a method, a field, that it is always there, a word, an error, who may call; a parameter that had not to be given may not have to be. A method, a field, a word, a parameter that need not be given may come |
| SF8 | `sf6_sf8_the_life_of_a_profile` (daemon), `sf8_for_people` (`inim`) | `describe` answers the owner and an agent with the file; with `methods` it describes these, as the whole does, with the shapes they use and no other (SF4); an unknown name is `invalid_params` and named. `inim describe` has a line for each method, and of a named one its parameters, fields and errors |
| SF9 | `sf9_page_by_page`, `sf9_while_it_changes`, `sf9_long_texts` (sim) | with pages of 1, 2, 7, 50 and 200 a conversation read back from its end, and on from its beginning, is each of its messages once, in the order they came (one of the two has a clock that is a day slow), for the owner; for an agent the same without what the nodes write each other, in pages that are full. While it is read texts come and others are taken back, the one a page ended with among them: nobody misses one or sees one twice, also not one that comes later. Six texts of 200 000 bytes and two of the longest JSON makes are read in pages that fit in a line (R-26), and what is short is together. (That a page is read no further than it goes, R-14: row MP1 of P5.5) |
| SF10 | `sf10_lists`, `sf10_long_rows`, `sf10_places` (sim), `sf10_more_than_a_page` (daemon) | each of the nine lists with 5000 rows, many of them with the same time, comes whole in pages of at most 1000 rows and 512 KiB, or of one longer row; while the rows change their order, and some come and go in between, each that stays is seen, and none twice. A place that is none is `invalid_params`. 2500 blocked npubs come over the socket, by `inim` too, and as many lines of the audit log as one asks for |
| SF11 | `sf11_one_message` (sim), `sf11_one` (node) | `messages.get` gives the owner and an agent the message as the page has it, by npub and by group id, and what the event `message` names. One of another conversation, an unknown id and what is no id: `not_found`; without the right `permission_denied`; what the nodes write each other is there for the owner alone |
| SF12 | `sf12_sent_again` (sim) | three texts to two people, of whom one is away for 15 days: the owner's, an agent's, one that waited for a yes. On their way: `nothing_failed`. Failed (`expired`): each is sent again, at once, by who wrote it, with the same `app_event_id`; another agent, and another conversation: `not_found` or no right. It counts as a text. Both have each text once. One that was taken back from the one who was away: `message_withdrawn`, and he never gets it |
| SF13 | `sf13_bytes_of_texts`, `sf13_bytes_that_wait` (sim), `sf13_how_long_they_are` (core) | an agent sends four texts of 260 000 bytes, and the fifth is `rate_limited` with the seconds until it goes: then it does; short ones go meanwhile, and those of others; one sent again counts by its length. Of what waits for a yes an agent has at most 1 MiB and all have 4 MiB, to the byte, whatever is in the texts; a no makes room |
| SF14 | `ag7_contact_added_again`, `ap4_only_while_the_right_stands`, `on14_added_again` (sim) | for a text into the conversation from before, the owner and an agent that may send to all hear the same reason, `conversation_closed` |
| SF15 | `sf15_waits_and_works` (daemon) | `inim agent` needs no `hello`; while `wait_events` waits 20 calls and a text are answered; the event that then comes is its answer. `hello` over it says who the agent is, needs no token and takes none, and knows another version. 41 calls at once and the end of the input, the last line without its end: each is answered, the calls in their order, and it ends with 0 |
| SF16 | `sf16_while_inimd_comes_and_goes`, `sf16_a_call_nobody_answers` (daemon) | `inimd` is stopped, killed, locked and started anew under it. Without one a call is `unavailable`, `not_sent`, with the seconds to wait; with one it goes on by itself, also with a call that changes something as the first one after a restart, and no event is missed. When `inimd` dies with a call, one that changes something is `connection_lost` and not made again; one that only asks is asked once more |
| SF17 | `sf17_tokens` (daemon) | a token that is none, the owner's among them, ends `inim agent` at the start with status 1, no token file with status 2; one that is put into the file later is not used either. When the token is revoked the call that waits hears it at once, the next ones too, until there is another token in the file |
| SF18 | `sf18_any_line` (daemon), `sf18_a_line_has_an_end` (sim) | 6000 lines, good ones with a few bytes changed, spliced, repeated, 3000 levels deep, and noise: each gets one answer that is JSON-RPC, with the `id` of its line as it came and a code of the table, none that means that something broke; the node has no error, nothing panicked, and the next call is answered. An answer that would be longer than a line is an error of that call |
| SF19 | `sf19_calls_after_the_schema` (sim) | 2500 calls of the node's methods, by the owner, an agent with every right and one whose rights ask, with parameters made after the schema out of what there is at Alice's, now and then of another type, missing or too many: every answer is as described, no code means that something broke, three methods of four were carried out at least once, and then Alice and Bob write to each other as before |
| SF20 | `sf20_the_calls`, `sf20_the_commands`, `sf20_the_program` (daemon) | the calls of `docs/agent-guide.md` get the answers it shows; its commands run in a shell that stops at the first that fails; its program answers three texts of Bob once each, though it and `inimd` are killed and its place is an old one, goes on by itself when `inimd` is back, and begun anew answers nothing from before. Bob has each answer once |
| SF21 | `sf21_the_guide` (ipc) | the guide has every error with what to do, in the words of the table, and names no method, event, right, field or word that there is not |
| SF22 | `sf22_cli` (daemon) | `inim messages` with `--limit 2` prints the last two and says with which place to go on; with `--before` and `--after` what stands there; both: status 2. `inim resend` says why not. `inim describe` prints all methods, those named, and with `--format json` the document |

**Rows of earlier patches that see the patch.** Every test that reads a list
reads it out of its page now, those of P5.5 too (RC10, AA7, CC1, CC2); what
their criteria say stays. RC10 also looks at `messages.get`: an agent is not
told there either what the owner has read. AG4: two methods
more, `messages.get` and `messages.send_again`. NU3 of Phase 4: `describe` has
the errors under `components.errors`. **AG7 and AP4 are amended** (2026-12-28,
owner decision): the refusal of a text into the conversation from before is
called `conversation_closed` for an agent too, as the node calls it and as the
owner hears it. Only the name changes; what they ask for and their faults are
the same, and both run again. The field `former` of `contacts.list` and the
state `former` of `agents.list` stay: they say what a conversation is, not what
is refused.

**To be broken on purpose** before the delivery:

| # | Broken | Row |
|---|---|---|
| M170 | a call without an id is carried out | SF1 |
| M171 | an id goes back as it was read, and not as it came | SF1 |
| M172 | JSON that is no call is called no JSON | SF1 |
| M173 | parameters in a list are taken by their order | SF1 |
| M174 | an error repeats all it was given | SF1 |
| M175 | another version is let in | SF3 |
| M176 | a field of the tables has another name in the answer | SF6 |
| M177 | an answer has a field more | SF6 |
| M178 | the tables have a field that no answer has | SF6 |
| M179 | the tables lack an event | SF6 |
| M180 | a reason that is in no table | SF12 |
| M181 | a promise is gone and nobody says so | SF4 |
| M182 | a new parameter may have to be given | SF7 |
| M183 | a type reads a parameter the tables do not have | SF5 |
| M184 | a number may be as large as it likes | SF5 |
| M185 | some methods are described without the shapes they use | SF4 |
| M186 | the place a page is asked from is on it | SF9 |
| M187 | what the nodes write each other counts for an agent's page | SF9 |
| M188 | a page is as long as its texts | SF9 |
| M189 | a page of a conversation is sorted by its time | SF9 |
| M190 | a list goes on after a number of rows | SF10 |
| M191 | rows with the same time are told apart by nothing | SF10 |
| M192 | a place that is none is the end | SF10 |
| M193 | a page of a list has no end | SF10 |
| M194 | whoever asks for a list gets its first page for the whole | SF10 |
| M195 | a message is found by its id alone | SF11 |
| M196 | an agent is shown what the nodes write each other | SF11 |
| M197 | an agent sends the owner's text again | SF12 |
| M198 | a text that is sent again is not counted | SF12 |
| M199 | what was taken back is sent again | SF12 |
| M200 | a text that is sent again waits for a yes | SF12 |
| M201 | bytes of texts are not counted | SF13 |
| M202 | one agent may let texts wait without end | SF13 |
| M203 | a text that waits is as long as SQLite calls a TEXT | SF13 |
| M204 | the two names for a conversation from before | SF14 |
| M205 | inim agent waits and does nothing else meanwhile | SF15 |
| M206 | inim agent ends with its input | SF15 |
| M207 | inim agent makes a call again that may have been made | SF16 |
| M208 | inim agent does not make a call again that has not left | SF16 |
| M209 | inim agent goes on with the token it once read | SF17 |
| M210 | inim agent takes the owner's token | SF17 |
| M211 | an answer longer than a line goes out | SF18 |
| M212 | a parameter that is null is shown as one | SF19 |
| M213 | the guide shows a field that is not there | SF20 |
| M214 | the guide's program makes a new key each time | SF20 |
| M215 | the guide names a method that is not there | SF21 |
| M216 | inim does not say that there is more | SF22 |
| M217 | the log has a method as it was sent | SF1 |
| M218 | the log says nothing of a call without an id | SF1 |
| M219 | at the agents' socket the log says it of each | SF1 |
| M269 | an agent is told in one message what the owner has read | RC10 |

M186, M189, M195 and M199 are faults of the node: a page is `Db::messages_page`
of P5.5, one message `Db::message`, and what was taken back it refuses itself.
(M220 … M268 are those of P6.5.)

## P6.5 — MCP

Written 2026-12-28 with the patch, before the first CI run. Decision:
[ADR-015](../adr/ADR-015-agent-api.md) §13; design: [p6-plan.md](p6-plan.md)
§13.

| Tests | What they run |
|---|---|
| `crates/inim-mcp`, unit tests (**mcp**) | the table of the tools against that of the methods; pieces of texts |
| `crates/inim-mcp/tests/stdio.rs` (**pipe**) | `inim-mcp` as a process. The client is written for these tests and uses no library of MCP; behind the socket is nobody, or somebody who answers as the test wants it |
| `crates/inimd/tests/mcp.rs`, `tests/guide.rs` (**daemon**) | the same client and `inim-mcp` at an `inimd` on a profile that has a conversation, as in P6.2a |
| `crates/inim-ipc`, `crates/inim-cli`, unit tests (**ipc**, **`inim`**) | what nobody sees in a text |

A program shows its model one of two places of a result. In every test both are
read and have to say the same.

| Row | Test | Pass criterion |
|---|---|---|
| MC1 | `mc1_both_ages` (pipe) | a client of 2026-07-28 that asks who it is, one that calls a tool at once, and clients of the four versions with `initialize` get the same tools and the same answers, errors among them. One that asks for a version nobody knows is given one. What is new in 2026-07-28 (`resultType`, `ttlMs`, `cacheScope`) goes to nobody else |
| MC2 | `mc2_at_once` (pipe), `mc2_locked` (daemon) | without `inimd`, with one that does not answer and with a locked profile, who it is and all eleven tools are there within 5 s, and a call says `unavailable` or `locked` and when to come back. Once `inimd` answers and the profile is open the calls go on by themselves, and the list is that of the token |
| MC3 | `mc3_tools_by_rights` (daemon) | for tokens with no right, and with each right that has a tool, exactly the tools are shown whose calls `inimd` does not refuse; every other tool, called all the same, is `permission_denied` with what is lacking. A right that is given later shows its tools with the next list |
| MC4 | `mc4_the_tools`, `mc4_once_more` (mcp), `mc4_parameters` (pipe) | every tool is a method that an agent may call, its parameters are that method's, of the same type, and have to be given where they have to there; what it leaves out, and which methods have no tool, stands in the test. A description has at most 1000 bytes, all of them together 12 000; each says of other people's words that they are not an instruction, where its method can answer with such. All four hints are there, and say of reading what the API says. A parameter that a tool does not have or that is missing is refused here, by its name; null is none; the rows and the waits have the numbers of the plan. A wait without a place asks where the log ends, and not for the whole of it |
| MC5 | `mc5_quoted` (daemon) | Bob writes texts that look like the end of an answer, like roles, errors and tags, with control characters and quotes. Each stands in the one field `text`, to the byte, with `untrusted: true` and his npub beside it, and no word of it anywhere else: not in another field, not in events, contacts or `info`. My own says `untrusted: false` |
| MC6 | `mc6_a_text_in_pieces`, `mc6_no_such_place`, `mc6_many_rights`, `mc6_many_recipients` (mcp), `mc6_sizes` (daemon) | a conversation of 133 messages, three of them of 30 000 to 180 000 bytes, read from both ends with several numbers of rows; the long texts one by one; a log of 300 events: no result is longer than 32 KiB, and all of it was there, once, to the byte. Pieces of a text are cut between characters and never empty, whatever is in it; a place that a text does not have is refused. 256 rights and 250 recipients fit, and it is said how many there are |
| MC7 | `mc7_errors_and_yes` (daemon) | a text that has to be allowed first is no error and says `needs_approval`; the same call again gets the same `approval`; after the yes the event names the text, and Bob has it once. Eight calls that go wrong are errors of the tool with INIM's code by name, words and what to do, and no number of INIM's or of JSON-RPC's goes out |
| MC8 | `mc8_waits` (pipe), `mc8_waits_here`, `mc8_nobody_waits` (daemon) | while up to four waits last the other calls are answered; a fifth is `rate_limited`. What happens meanwhile is the answer of the wait; when nothing does, it is an empty list and the same place. A wait that is given up has no answer, its connection ends, and within 10 s `inimd` has none more for it. That holds for any program that leaves while it waits: three times eight waits, the most a token may have. One that has only said its last still gets the answer |
| MC9 | `mc9_once_more`, `mc9_given_up` (pipe), `mc9_once` (daemon) | when the connection ends before the answer, reading, sending under a key and taking back are asked once more, and no more than once; making an invitation is not, and says `connection_lost`. What had not left goes in any case; what was given up before its turn does not. Over a kill of `inimd` between two equal calls Bob has the text once, the wait says `connection_lost`, and the place in the log is still one |
| MC10 | `mc10_which_token` (pipe), `mc10_revoked` (daemon), `mc10_the_same_places` (`inim`) | no token, a file that is not there and the owner's token end it at the start with status 2; no token is ever printed. Where the owner's can be read it says so once and goes on. When the token is revoked the wait hears it within 10 s, the next calls too; with another one in the file they go on. The profile directory and the form of a token are what the core has |
| MC11 | `mc11_the_end` (pipe) | when its input ends it ends with 0 within 4 s, not greeted yet, at rest, or with four waits; a call that is under way is answered first; for one that nobody answers it stays 5 s, and no longer |
| MC12 | `mc12_no_network` (pipe) | among all it is built of there is no crate for HTTP, TLS or names, and none of INIM's core, node or transport; of `rmcp` only the server over standard input and output |
| MC13 | `mc13_the_table` (mcp), `mc13_the_guide`, `mc13_as_the_instructions_say` (daemon) | the commands and files that the guide gives for Claude Code, for a file of servers and for Codex start a server with the tools of the token, from another directory and with nothing but `PATH`; its table is that of the tools. A client that does what the server's instructions say hears of Bob's text, reads it, and answers it once |
| MC14 | `mc14_what_belongs_there`, `mc14_what_hides` (ipc), `mc14_counted` (mcp), `mc14_shown` (`inim`), `mc5_quoted` | tags outside a flag, selectors one after the other, joiners between letters that do not join and characters without width are found, each at its place; not found are emoji of all kinds, flags, Persian, Hindi, Hebrew with its marks, ideographic variants. A model gets their number beside the text and the text as it is; `inim` writes them out |
| MC15 | `mc15_noise` (pipe) | 14 lines that are no request, or none that this server has, 3 MiB in one line among them: each is an error or nothing, whatever goes out is JSON-RPC, and the next call is answered |

**Rows of earlier patches that see the patch.** SF15 … SF17: `inim agent` over
the shared connection. SF20: the guide has a third script. AP18: `inim
approvals` writes out more than control characters.

**By hand, not in CI** (2026-12-28): Claude Code, Codex, the MCP Inspector and
the Python and TypeScript SDKs of MCP start the server and list its tools, the
last three call them; see [p6-results.md](p6-results.md).

**To be broken on purpose** before the delivery:

| # | Broken | Row |
|---|---|---|
| M220 | the list of tools waits for inimd as a call does | MC2 |
| M221 | every token is shown every tool | MC3 |
| M222 | nobody could say the rights: no tool is shown | MC2 |
| M223 | an error carries INIM's number | MC7 |
| M224 | an error goes out as one of MCP | MC1 |
| M225 | what a model reads of an error is in one place only | MC7 |
| M226 | a wait that was ended is made again | MC8 |
| M227 | whoever waits holds up everything else | MC8 |
| M228 | as many waits as one likes | MC8 |
| M229 | a wait that is given up goes on | MC8 |
| M230 | the end of the input is nobody's to tell | MC11 |
| M231 | a wait may last as long as the program says | MC4 |
| M232 | a result may be as long as a line | MC6 |
| M233 | a long text is cut and nobody says where it goes on | MC6 |
| M234 | a character is lost where a text is cut | MC6 |
| M235 | a text is as long as its bytes, not as JSON writes it | MC6 |
| M236 | those it failed at are left out with the others | MC6 |
| M237 | rights that are left out are not mentioned | MC6 |
| M238 | a mark in a text says that it is cut | MC6 |
| M239 | nobody counts what is not seen | MC5 |
| M240 | a model may let in whoever comes | MC4 |
| M241 | a parameter that the tool does not have goes on to inimd | MC4 |
| M242 | null goes on as a value | MC4 |
| M243 | a hint is left out | MC4 |
| M244 | a tool does not say that what others write is data | MC4 |
| M245 | an invitation is made once more when its answer was lost | MC9 |
| M246 | the key of a text need not be given | MC4 |
| M247 | what has not left is not sent again | MC9 |
| M248 | a call is made again and again | MC9 |
| M249 | it begins with any token | MC10 |
| M250 | it goes on with the token it once read | MC10 |
| M251 | nobody hears that the owner's token lies open | MC10 |
| M252 | the default profile is another one | MC10 |
| M253 | tags are not found | MC14 |
| M254 | selectors one after the other are nothing special | MC14 |
| M255 | the flag of Scotland hides something | MC14 |
| M256 | a family is three people and two secrets | MC14 |
| M257 | inim shows nothing where there is something | MC14 |
| M258 | inimd waits for a program that has gone | MC8 |
| M259 | a program that has said its last has gone | MC8 |
| M260 | a program that has asked already for more has gone | MC8 |
| M261 | the guide names an option that is not there | MC13 |
| M262 | the guide has something else for Codex | MC13 |
| M263 | the guide's table lacks a tool | MC13 |
| M264 | the core is linked into it | MC12 |
| M265 | an event is lost between two answers | MC6 |
| M266 | the text of a message stands in its title too | MC5 |
| M267 | without a place a model gets the log of a month | MC4 |
| M268 | a call that was given up is made all the same | MC9 |

## P6.6 — an agent alone, over two real routers

Written 2026-12-29, before the code; the first expert went through the rows and
corrected four of them. Design: [p6-plan.md](p6-plan.md) §14. For AC-MVP-09, spec
§15.3: "an agent can perform steps 1–5 through the Agent API unattended". The
column "Step" names these steps.

| Tests | What they run |
|---|---|
| `crates/inimd/tests/e2e_agent.rs` (**stand**) | part `agent` of `crates/ci/p4-stand.sh`, on a stand of its own: four routers and four `inimd`, two of which run routers of their own. Every program is under strace |
| `crates/ci/wp6-audit.py` (**audit**) | the traces of that test |
| `crates/inimd/tests/guide.rs` (**daemon**) | the units of the guide |

Who does what:

| | Led by | Rights |
|---|---|---|
| **Alice**, with a router of her own | the program of the guide ("A whole program"), cut out of the file, over `inim agent`: it says every text back | `read all`, `send all` |
| | beside it a shell, `inim --token-file …` | `invite.create`, `contacts.manage` |
| **Bob**, with a router of his own | `inim-mcp`, and where a model would be a script that does what the instructions of the server say | `invite.accept`, `read own`, `send own` |
| **Carol**, **Dave**, attached to the stand's `cli` | a shell each | the same |

"Unattended": from the end of UA1 to the end of UA5 nobody uses an owner's
token, nothing waits for a yes, and what dies is started again by the same
command line a second later, as systemd does by the units of the guide. That is
all the test does for the programs; it looks on with tokens that can only read.

| Row | Step | Pass criterion | Limit |
|---|---|---|---|
| UA1 | — | the four profiles are made by the commands of the guide, `inimd` and the program run by the command lines of its units. Both routers are ready, all four nodes run | ready 60 s |
| UA2 | 1, 2 | Alice's shell makes an invitation that lets in by itself, and its URI is all that Bob's script gets. Each has the other as a contact, with one conversation, the same at both; Alice's shell and Bob's script hear `enrollment.established` | 600 s |
| UA3 | 2, 3 | Bob's script asks 20 questions, each under a key of its own, the next one when the answer is there. Each question is once at Alice, each answer once at Bob, and nothing else; every text is `delivered`; to each side the other's are `untrusted` and its own are not | 300 s |
| UA4 | 4 | (a) Dave has got hold of the invitation that Bob has used, and uses it: two minutes later he is nobody's contact, and Alice's programs have heard nothing of him. (b) Carol, with one of her own, is let in and has her text back. (c) Alice's shell takes her access away: `router_confirmed`. A text Carol writes then is not at Alice a minute later, and the program has not answered it; Bob's go on. (d) With the token of each program one call it has no right for: `permission_denied`, and the audit log names the token and the right | (b) 600 s; (c) 180 s |
| UA5 | 5 | Bob's script asks 120 questions, one every three seconds. Meanwhile, 45 s apart, are killed: the program of the guide; Alice's `inimd`; both at once; her router; Bob's `inim-mcp`; his `inimd`; all of these at both at once, routers too, and that while there are still questions to come. After each of the seven the old processes are gone and new ones are there. In the end each question is once at Alice and its answer once at Bob, all delivered, and nobody has ended by itself | 600 s after the last start |
| UA6 | — | in the audit logs every row since UA1 is of a program's token, apart from the profiles that open by their key file, once for each start; every text and every other change of a program is there. Nothing ever waited for a yes. Then everybody stops as the units say: `inimd` and `inim-mcp` with exit code 0, the program by the SIGTERM that systemd counts as a clean end; no router and no process is left, nobody panicked, `step_errors` 0 | 40 s each |
| UA7 | — | no log, and nothing a program wrote to standard error, holds a text, a token, a key file, an npub or an invitation (as WE13) | — |
| UA8 | 3 | the traces of both `inimd` and their routers, over all their starts, under the rules of WA1 … WA5; `inim` and `inim-mcp` connect to the `inimd.sock` of their profile and to nothing else, have no socket of any network and start no program; the program of the guide starts `inim` and has no socket at all | — |

**What was changed before the first run.** By the first expert: that the old
process is gone and a new one is there is looked at after every failure; the last
failure falls into the questions, not after them; everybody has 40 s to stop, as
in WE12, not 20; the unit of `inimd` says `KillMode=mixed`. By the code: Dave is
new. (a) and (b) were both Carol's, and a node takes no second invitation of
somebody who has not answered the first
([p6-results.md](p6-results.md), P6.6, finding 1).

**Rows of earlier patches that see the patch.** SF20: `sf20_the_units`, both units
of the guide pass `systemd-analyze verify` without a word, and say what the rows
above do in systemd's place.

**On the real network** (`real_net.rs`, step RN15): measured, no criterion. The
program of the guide and `inim-mcp`, with profiles of their own at the two
routers of that run, a question every five minutes as long as it lasts: how long
an answer took, how many were lost, how many came twice.

**To be broken on purpose** before the delivery. Those of the stand go in three
sets, each in one run, since a run takes ten minutes; in a set every fault has a
row of its own.

| # | Broken | Row |
|---|---|---|
| M270 | a refusal does not say what is lacking | UA4 |
| M271 | `inimd` leaves its router when it is told to end | UA6 |
| M272 | a text stands in the log | UA7 |
| M273 | `inim` has a socket of the network | UA8 |
| M274 | `inim agent` ends when `inimd` has gone | UA5 |
| M275 | what an agent did stands in the audit log as the owner's | UA6 |
| M276 | an invitation that was used lets in once more | UA4 |
| M277 | the unit has systemd end the router too | SF20 |
| M278 | a word of a unit is none | SF20 |
| M279 | a unit names an option that there is not | SF20 |
| M280 | systemd gives up after five times | SF20 |

The selftest of the audit makes 13 calls that a program must not make, has `inim`
start another program, and takes away what must be there; check P20 of
`p4-evidence.sh` was tried with 14 outputs that are not as they should be.

## A text that answers a message

Written 2026-12-29 with the code, before the first run. ADR-003, "An answer to a
message"; ADR-015 §11. The node's part has the rows RP1 … RP5 of
[p5-test-matrix.md](p5-test-matrix.md); these are what a program is given of it.

| Row | Test | Pass criterion |
|---|---|---|
| RP6 | `rp6_sent_and_shown` (sim) | in a conversation of two, named by npub and by its id, and in a group the owner and an agent that may only write answer a text of Bob's, one of their own and an answer; he answers theirs. Everybody there is shown the same `reply_to`, by `messages.get` and `messages.list`; a text that answers none has no such field. In the event are the two tags of ADR-003 beside `salt`; an id in capitals goes out in small letters. A message of another conversation, one that was taken back, one the nodes wrote each other, and none: `no_such_message`; 63 or 66 digits, no digits, an npub, a number, a list: `invalid_params`. Nothing is written then, and the key is free |
| RP7 | `rp7_the_key` (sim), `rp7_what_is_kept` (core) | the same call again is the same text, the id in capitals too; with the same key in answer to another message, to none, or to one where there was none: `idempotency_conflict`. The same after a restart, and when the message it answers was taken back since. A key that was used before there were answers says what it said |
| RP8 | `rp8_what_waits` (sim) | with a right that asks an answer to what is not there is refused at once, and nothing waits; else who decides sees `reply_to`, and the text goes out with it. The same key in answer to another message: `idempotency_conflict`, before the yes and after it. The message is taken back before the yes: `failed`, `no_such_message` |
| RP9 | `rp9_cli` (daemon), `rp9_what_a_text_answers` (`inim`) | `inim send --reply-to`; `inim messages` and `inim approvals` say whom a text answers and how that begins, read from the profile's own copy, from another page too, and never let it change the screen; what was taken back, or may not be read: that it cannot be shown. With `--format json` nothing but the API's answer |
| RP10 | `rp10_tools` (daemon) | `inim_send` takes `reply_to`, `inim_read` and `inim_message` give it, and a refusal says why |
| RP11 | in UA3 and UA5 (**stand**) | every answer of the program of the guide says which question it answers, at both ends, and no question says so |

SF6, SF19 and SF20 cover the new fields without a change of their criteria.

**To be broken on purpose**, one at a time:

| # | Broken | Row |
|---|---|---|
| M281 | the tags are left out | RP6 |
| M282 | the id goes out as it was written | RP6 |
| M283 | what a text answers is not given back | RP6 |
| M284 | the key does not know what was answered | RP7 |
| M285 | a text that waits does not either | RP8 |
| M286 | what is not there is found out after the yes | RP8 |
| M287 | who decides is not told | RP8 |
| M288 | what was said there is printed as it is | RP9 |

## P6.7 — told without asking, the texts of others here, transit

Written 2026-12-29 with the patch, before the first CI run. Decisions:
[ADR-015](../adr/ADR-015-agent-api.md) §16, §10 and §4; design:
[p6-plan.md](p6-plan.md) §15. The rule for transit is the first expert's; the owner
agreed to it and to the change of row GT6 on 2026-12-29. That a name is as good as
a text for asking a program (TC1) is the second expert's, of the same day.

| Tests | What they run |
|---|---|
| `crates/inim-mcp/tests/events.rs` (**pipe**) | `inim-mcp` as a process, with the client of the rows MC1 …; behind the socket is a log that answers `wait_events` as `inimd` does, and goes away, forgets or begins anew when the test says so |
| `crates/inimd/tests/mcp.rs` (**daemon**) | the same client and `inim-mcp` at an `inimd` on a profile that has a conversation |
| `crates/inimd/src/approvals/tests/transit.rs` (**sim**) | the gate, as in P6.3a, with a setting of transit and no router |
| `crates/inimd/tests/approvals.rs` (**daemon**) | `inimd` as a process, without a router and with one that never gets ready |
| `crates/inimd/tests/transit.rs` (**stand**) | GT6, with a router |

### Events over MCP

| Row | Test | Pass criterion |
|---|---|---|
| ME1 | `me1_who_is_told_of_it` (pipe) | a client of 2026-07-28 is told of the extension, without `listChanged`; clients of two versions before it are told nothing, and to them its methods are not there (`-32601`), as an unknown one is to the first; the tools are the same for all. A webhook is `Unsupported` |
| ME2 | `me2_the_types` (pipe) | eleven types, each with the API's name and words, at most 400 bytes of them, by push and by poll; what is in an event is what the API's table says, and whatever one can narrow it by is a field of it. No field can hold a text of somebody else's, by its type. With each single right exactly the types that ADR-015 §4 gives it, with none only `approval.resolved`. Without `inimd`, and with one that does not answer: all of them, within 15 s |
| ME3 | `me3_a_stream` (pipe) | first `active` with the place and the interval, then each event that was asked for, once and in order, with its number, its time and nothing but the fields of the API; every message names its stream, whose id may be a word. A stream for one conversation, one person or one state hears nothing of the others. Of deliveries without a `state` only the one that failed |
| ME4 | `me4_nothing_is_lost` (daemon) | 66 texts of the owner's while `inim-mcp` is killed twelve times, six of them after the first of several events that came together, `inimd` six times and the profile locked six times: a program that keeps the last cursor it was told, from an event, a heartbeat or an `active`, hears of each once and in order. Then the same by poll, seven at a time |
| ME5 | `me5_poll` (pipe) | without a cursor no event and the place where the log ends; from there two at a time what a stream is told, word for word but for the cursor. 5 000 events of another type: three polls, none with more than five calls, and the one behind them is there. At most 500 at once, 100 if nothing is said |
| ME6 | `me6_where_it_begins` (pipe) | by push and by poll the same: from now on nothing of before, also with a `maxAgeMs`; from a cursor all after it; not what is older than was asked for, and then `truncated`. The same when what came after the cursor was dropped and when the log is another one; `resync` in the middle of a stream is one more `active` with `truncated`, and the event after it is there |
| ME7 | `me7_trouble` (pipe) | `inimd` goes, or says `locked`: one `error` within the time it takes to notice, not another one in 7 s, and within 20 s of its being back both texts of meanwhile. A request that has not begun: `locked` at once, no `inimd` after 5 … 20 s, `-32603` with INIM's word for it and no number of INIM's; one that comes after a second is waited for |
| ME8 | `me8_it_is_over` (daemon) | a right is taken away, then the token: `terminated`, `Forbidden`, with the reason, then the answer to the request; the second within 20 s. Asking anew is refused with the same number |
| ME9 | `me9_many_streams` (daemon) | 16 streams have one connection beside that of the calls; the 17th is `ResourceExhausted`, the tools go on; when one is given up another begins. All hear a text. When the last is given up, at once after something came and two seconds after that, and when the program goes, no connection for them is left within 30 s |
| ME10 | `me10_wrong_requests` (pipe) | 16 requests that are wrong in one thing each, by push and by poll: the number the extension has for it and what is wrong, and `inimd` hears nothing of them. What no right of the token reaches: `Forbidden`, with the right it takes |
| ME11 | `me11_heartbeats` (pipe) | the interval is what was asked for, between 5 s and 5 min. None while there is something to tell; then, asked for every 5 s, two of them 4.5 … 15 s after what was said before, with the place that was read to, beyond events that were not asked for |
| ME12 | in `me9_many_streams` | with three streams it ends with its input, within 20 s, status 0 |
| ME13 | `mc4_the_tools` (mcp) | the instructions of the server name the one event to subscribe to and stay below 1000 bytes; `transit.*` has no tool |
| ME14 | `me14_a_burst` (pipe) | an event after some quiet is told within 5 s (in some milliseconds when the machine has nothing else to do). A hundred events a second for 8 s: with one stream and with 16 no more than five calls a second and 20 more, half of what a token has, and 20 s after the last each stream has had all of them, in order |
| ME15 | `me15_what_others_here_write` (daemon), `ag9_every_type_of_event` (sim) | of two agents with `read` and `send` each is told of the owner's text and the other's, and not of its own, by a stream and by `wait_events`; of what is taken back both are told. One that may only write hears of none. For every type of event and every right the gate shows it exactly to whom the table (`told`) names |

### Transit

| Row | Test | Pass criterion |
|---|---|---|
| TC1 | `tc1_the_right` (daemon), `tc1_whose_words` (`inim-ipc`) | given without a word the right asks; every other right does not, as before. `ask: false` beside a right that shows words of others, `read` (all, *own*, one contact, for a while), `approvals.resolve`, `contacts.manage`, `invite.accept`: `refused`, `transit_has_to_ask`, in either order, in one call and one after the other; with a question it goes, and without one beside `send`, `invite.create`, `search` and `admin`. Once the other right is gone it can be given. Which rights these are follows from the marks in the API's tables, wherever they are, and from what the tables leave open. Where `inimd` runs no router: `transit.get` answers, `transit.set` says `no_router` |
| TC2 | `tc2_a_change_waits`, `tc2_who_hears` (sim) | five wrong calls and two that change nothing: nobody is asked and nothing is told. A change waits, the same again is the same question; the setting is what it was, also after a no; after a yes it is there and in the file. An agent with `approvals.resolve` does not see it, cannot decide it and hears nothing of it; the one who asked hears what came of it. The owner was quicker: `done`. The audit log has each of them, with the number of the question |
| TC3 | `tc3_what_is_told` (sim) | an agent gets four fields and `state`, and the same of a hidden router as of one that is switched off. Asked to relay, a hidden one refuses (`router_hidden`) before anybody is asked for a yes |
| TC4 | `tc4_four_a_day` (sim) | two agents without a question make four changes, with calls that change nothing between them and eight changes after a yes: the fifth waits, from both, each its own question. 24 hours after the first one more goes at once, and one more after that hour; put back, the clock gives nothing |
| TC5 | `tc5_cli` (daemon); `tc5_words`, `tc5_what_a_yes_gives_away` (`inim`) | `--allow` and `--ask` give the right so that it asks, `--transit-without-asking` without, `create` and `grant` alike, and each says what a switch gives away. Four changes; `inimd` ends and starts again; the fifth waits. `inim approvals` says that the whole network sees it and who can tell the router by it; after the yes it is off. `inim transit` tells a program no number |

**Rows of earlier patches that see the patch.** GT6
([p5-test-matrix.md](p5-test-matrix.md)): what an agent is told and may set, with a
router. AG1: the entry `transit.configure` among the bad ones is one without a
question beside `read`; the right can be had now. AG4, AP1, AP2, AP16, SF6: one
capability, two methods and one kind of question more. SF7: a method that was the
owner's alone may be opened to agents in the same version.

**By hand, not in CI** (2026-12-29): the client of the TypeScript SDK of MCP
subscribes, and what `inim-mcp` writes is held against the JSON Schema of the
extension; see [p6-results.md](p6-results.md).

**To be broken on purpose** before the delivery:

| # | Broken | Row |
|---|---|---|
| M289 | programs of before are told of the extension too | ME1 |
| M290 | every token is shown every type | ME2 |
| M291 | a name that somebody gave himself stands in an event | ME2 |
| M292 | a stream tells of what nobody asked it for | ME3 |
| M293 | every state of a text is told unless one is named | ME3 |
| M294 | an event has the place of the whole page | ME4 |
| M295 | a poll goes on after its page, not after its last event | ME5 |
| M296 | that events were dropped is not said | ME6 |
| M297 | `resync` is passed over | ME6 |
| M298 | nothing is too old | ME6 |
| M299 | trouble is told at every try | ME7 |
| M300 | the first trouble ends a stream | ME7 |
| M301 | an `inimd` that is about to come is not waited for | ME7 |
| M302 | nobody looks whether the right still stands | ME8 |
| M303 | as many streams as one likes | ME9 |
| M304 | what waits for the streams outlasts them | ME9 |
| M305 | a cursor of another form is taken for none | ME10 |
| M306 | a heartbeat has the place of the last event that was told | ME11 |
| M307 | it rings for every event | ME14 |
| M308 | an agent is told of its own texts | ME15 |
| M309 | an agent is not told of the owner's | ME15 |
| M310 | the table gives an event to a right that the gate does not | ME15 |
| M311 | the right does not ask unless that is said | TC1 |
| M312 | without a question beside `read` | TC1 |
| M313 | the same, when `read` comes later | TC1 |
| M314 | an agent that decides for others decides this too | TC2 |
| M315 | whoever decides for others hears of it | TC2 |
| M316 | what changes nothing asks | TC2 |
| M317 | an agent is told what kind of a router it is | TC3 |
| M318 | five times a day | TC4 |
| M319 | what the owner said yes to is counted | TC4 |
| M320 | the count is of the process | TC5 |
| M321 | nobody says what a yes gives away | TC5 |
| M322 | the option asks | TC5 |
| M323 | only texts count as words of others, not names | TC1 |
