# Phase 7 plan — INIM on Android

**Status:** plan (Phase 6 author, 2026-12-29), accepted by the first expert on
2026-12-30 with his changes to E-8 and to the name of a network; these and the answers
of the second are worked in (§10). No code yet. P7.1 begins right after P6.7.
Spec v0.12 §3, §5, §7.7, §7.8, §9.3, §10.1, §13 Phase 7, §14, §15.1. Register:
AC-P7-D01 … D09, AC-T-27, AC-P1-E08. Decisions that hold already:
[ADR-008](../adr/ADR-008-router-embedding.md) (the router is a library in the app),
[ADR-009](../adr/ADR-009-transit-policy.md) (transit on a phone),
[f14-hidden-router.md](f14-hidden-router.md) and
[network-changed.md](network-changed.md) (what a phone's router shows).

Criteria go into `p7-test-matrix.md` before each patch's first CI run, results into
`p7-results.md`.

The questions this plan answers: what the app takes from the core and what the core
lacks for it (§3, §4), in which order it is built (§7), what is measured on the owner's
tablet and when (§8, E-8), and what CI checks without a tablet (§9).

## 1. What the research found (2026-12-29)

"Read": in the source named. "Measured": tried here. [TV]: to be verified, and where.

| # | Finding | How | Handled in |
|---|---|---|---|
| R-1 | `inimd` has everything the app needs to be a client: sending once, events that last, pages, unread, receipts, reasons for people. It is a program, though, with arguments, signals, a socket file and a child process, and an app can have none of these | read: `main.rs`, `router.rs` | N1, N7 |
| R-2 | The router can be started once in a process (F-10). On a phone it starts anew when transit is switched (F-14), and after a fault | read: `InimEmbed.h` | §2 |
| R-3 | Google's own advice is to give a service that is always bound a small process of its own, so that the one with the screens can be put aside and its memory be taken | read: [service bindings](https://developer.android.com/topic/performance/memory/guide/service-bindings) | §2 |
| R-4 | A foreground service of the type `specialUse` has no limit in time and needs nothing but its permission. `dataSync`, which the specification mentions, ends after six hours a day and may not be started at boot. Whoever does not publish at Google Play is asked by nobody what it is for | read: [types](https://developer.android.com/develop/background-work/services/fgs/service-types), [limits](https://developer.android.com/develop/background-work/services/fgs/timeout) | §5 |
| R-5 | Android 17 puts a ceiling on the memory of each process. For one in the background on a phone with 4 GB it is 1 GB | read: [memory limiter](https://source.android.com/docs/core/perf/memory-limiter) | far away; CI keeps an eye on it |
| R-6 | Some phones lose their Wi-Fi in spite of a foreground service, the exemption and a wake lock: Briar left ten or so lying overnight | read: [Briar 2007](https://code.briarproject.org/briar/briar/-/issues/2007) | §5: INIM says so when it was cut off |
| R-7 | **An app learns the name of a Wi-Fi network only with the permission for the phone's location.** [network-changed.md](network-changed.md) §3 wants a hash of that name | read: [WifiInfo](https://developer.android.com/reference/android/net/wifi/WifiInfo) | N5: we do not ask for it, the name is made of what can be seen without |
| R-8 | tokio's clock and asio's stand still while the phone sleeps: what is due in ten minutes is due ten minutes *of being awake* later | read: `node_host.rs`; CLOCK_MONOTONIC | N5 |
| R-9 | The database can be opened by a key of the system (`PlatformKeystore`, Phase 2), but `initialize` and `unlock` do not offer it | read: `api.rs` | N2 |
| R-10 | One can put a name into an invitation, but not tell it to the contacts one has: `Node::set_profile` has no method, and `inim` no command | read: `node.rs`, `api.rs` | N3 |
| R-11 | `contacts.list` says how much is unread and not what was said last. A list of conversations as every messenger has it would take a call for each contact | read | N4 |
| R-12 | An invitation is some 460 characters long, 800 with the longest name: a QR picture with 85 fields a side, 109 at most. One screen reads that from another | counted: the vectors of ADR-005, the tables of ISO 18004 | §6 |
| R-13 | GitHub's Linux machines have KVM, so an Android system for x86-64 runs there at full speed. There is none for ARM | read: [emulator runner](https://github.com/ReactiveCircus/android-emulator-runner) | §9, N8 |
| R-14 | From 2027 a phone with Google's services installs an app without obstacles only if its developer has shown Google an ID. Others go another way, once, with a day's wait. It begins in January and comes to all countries in the course of the year | read: [August](https://www.androidauthority.com/google-android-advanced-flow-sideloading-rollout-begins-3700073/), [December](https://bitcritiq.com/android-sideloading-developer-verification/) | §11; the owner's, not now |
| R-15 | **The core builds for a phone as it is.** `inimd` for arm64-v8a, API 26, with the NDK that F-10 pins: not a line changed, no warning, SQLCipher with an OpenSSL of its own, secp256k1, the engine, the node, the transport. It asks the system for nothing but `libc`, `libm`, `libdl` and `liblog`, and is aligned to pages of 16 KB. 33 MB, made for speed and without optimisation over all crates | measured, on `e1e9c32f` with P6.7 | N1; how much smaller: P7.2 |
| R-16 | **So do the streams:** `inim-stream` with `aws-lc-rs`, which the specification has as [TV] for Android. Built, not run | measured, the same | Phase 9 on a phone |

## 2. Three processes

```text
 screens (Compose)        Android starts and ends it as it likes; holds no key
    │  API version 1, a line of JSON for a call, over a socket pair
    │  that Binder has handed over
 :core                    CoreService, in the foreground. inimd as a library:
    │                     the one owner of the profile, as spec §3 wants it
    │  I2CP and the control channel, two sockets in the app's own directory
 :router                  RouterService, bound by :core. libinim_i2pd.so,
                          started once, and gone with its process
```

The specification has the core in one process with the screens, called through
UniFFI, and F-10 the router in the process of the core. Both would work. Why three:

| | One process, or two | Three |
|---|---|---|
| The router has to start anew: transit is switched, or it has failed | the process of the core ends with it. The profile is closed; whoever opens it with a passphrase is asked for it, at night by nobody | the core goes on, as on a computer (row WE7) |
| A fault in the router, 83 000 lines of C++ that read what strangers send | takes the core with it, and what it overwrites or gives away is the memory with the identity, the texts and the keys | ends only itself. It is no wall against somebody who takes the router over: for Android both are the same app, and it may ask for the key as well |
| The app is put aside | the memory of the screens stays, since it belongs to a process that may not end | Android takes it; what remains is small and lives longer (R-3) |
| What is tested | another way to the core and to the router than on a computer | the same API, the same sockets, the same `inimd`. All the rows we have count |

What it costs: each process holds Android's own runtime once more. **P7.2 measures
both arrangements**, and since it is a line in the manifest, it can still be taken
back. P7.2 also has to show that Android never ends `:router` before `:core`, to which
it is bound (§9).

**What the specification says otherwise:** §3 and §4 have UniFFI between the screens and
the core, §10.1 leaves the type of the service open. P7.2 changes these lines.

UniFFI stays for what is no call of the API: some eight functions from the service to
the core (start, connect, stop, and what the phone knows, N5), and two the other way
(the key of the system, the router). It brings JNA with it, one library of a foreign
project more; its own generator for JNI is still marked as an experiment
([UniFFI 0.32](https://github.com/mozilla/uniffi-rs/blob/main/CHANGELOG.md)).

## 3. What the app takes from the core

Everything, as `inim` does: the owner's API, version 1. Whatever says something about
anybody is kept by the core and nowhere else; the app itself remembers the language and
what a notification shows. The Kotlin side of the API is **made from
`docs/api/openrpc.json`** by a script and compared by a test, as the tables of the guide
are, so the two cannot part.

| Screen (register) | Calls | Events |
|---|---|---|
| First start (D01) | `initialize`, `generate_identity` or `import_identity`, *`profile.set`* (N3), `box.screen`, `box.reading` | |
| Conversations (D04) | `contacts.list` with *`last`* (N4) | `message`, `message.queued`, `message.withdrawn`, `enrollment.established`, `profile.updated`, `resync` |
| A conversation (D04) | `messages.list`, `messages.get`, `send_message` with a key, `messages.withdraw`, `messages.send_again`, `messages.read`, *`messages.draft`* (N6) | `message.*`, `group.damaged`, `group.forked`, `group.recovered`, `contact.protocol` |
| Add somebody (D02) | `invite.create`, `invite.state`, `invite.revoke`, `invite.preview`, `invite.accept`, `enrollment.state`, `search.*`, `link.*` | `enrollment.*`, `invitation.expired`, `search.changed` |
| Who asks (D03) | `requests.list`, `requests.accept`, `requests.reject` | `enrollment.request`, `link.requests`, `box.requests` |
| A contact (D03) | `contacts.rename`, `enrollment.sas`, `contacts.revoke`, `contacts.revocation`, `blocklist.*`, `receipts.policy` | `revocation.changed`, `profile.updated` |
| Status (D05) | `info` | `node.*`, `resync` |
| Settings (D08, D09) | `transit.*`, `receipts.policy`, `export_identity`, `list_audit_log`, *`profile.set`* | |
| Notifications (D06) | `wait_events`, `messages.get`, `contacts.list`; an answer: `send_message`, `messages.read` | `message`, `enrollment.request`, `message.not_delivered` |

If somebody with a later version takes this phone into a group before there are screens
for that (Phase 8), the group is shown and one can write there; what cannot be done yet
is said.

## 4. What the core lacks

| # | What | Where, whose |
|---|---|---|
| N1 | **`inimd` as a library**, and the program as a thin layer over it: start with a configuration, take a connection, stop. The program stays what it is, with all its rows | `inimd` (I) |
| N2 | A profile that the system's key opens: `initialize {mode: "platform"}`, `unlock {}`. Only where there is such a key: `unsupported` elsewhere, as today. **And a second way in, if the user wants one:** a passphrase that is kept nowhere, for the day when the system's key is gone. Today a profile has one protector (spec §9.3), and with this one everything would be lost | `inimd`, `inim-core` (I) |
| N3 | `profile.get`, `profile.set`: name, a few words about oneself. For the owner; for `inim` as well | `inimd`, `inim` (I) over `Node::set_profile` |
| N4 | `last` in `contacts.list`, for the owner alone: the last text, shortened, whose, when, how far it got | `inimd` (I), with the node's `messages_page` |
| N5 | **What only the phone knows**, said to the core by the service: another network and what it looks like (below); whether there is one; whether it costs money; whether the phone is being charged; that it has been asleep. The core tells the router (`network.changed`) and the node (`Node::network_changed`), looks at its clocks again, pauses transit | `inimd` (I); what the node and the router make of it is there |
| N6 | `messages.draft`: a text that is not finished, kept in the profile. Else it is lost whenever Android puts the screens aside, or lies outside the encrypted database, where Android keeps what a screen wants to have back | `inimd` (I), no table |
| N7 | The router is started by somebody else: what `router.rs` does with a child process (start, look after it, wait longer each time, stop) with a service of the app | `inimd` (I); the library takes `i2cp.unixsocket` and `inim.control.unixsocket` as the program does, beside `embedded`, which stays (the first expert) |
| N8 | `libinim_i2pd.so` for x86-64 too, for CI alone, or no emulator can run it | `build-android.sh` (the first expert) |
| N9 | Transit on a phone: hidden or relaying, for the network in which it was switched on; `mobile_conditions` | `transit.rs`, `router.rs` (I, with both) |
| N10 | The last lines of the log in memory, for the page on the state and to be handed on by the user. Nothing goes to Android's log | `inimd` (I) |
| N11 | For the tests: a few profiles on the simulated network with a socket each, as one program | `inimd`, feature `sim`, never shipped (I) |
| N12 | **How many tunnels of its own the router has, in and out, and how many bytes it has sent and received.** `transit.get` tells only of those of others; it gets fields more and no other changes. For E-8, and for the page on the state | the control channel (the first expert); shown by `info` for the owner (I) |

N7, N8 and N12 are one patch of the fork, after E13.3. P7.1 does not wait for it.

**The name of a network** (N5; the first expert's rule) is a hash, with a secret of the
profile, of what an app sees without any permission:

- the address of the IPv6 gateway (`fe80::…` of the default route), if there is one:
  each box at home has its own as a rule and keeps it, so two boxes of a kind differ;
- the address of the DHCP server, before Android 11 that of the IPv4 gateway;
- the name servers and the domain;
- the kind of network. Of a mobile one the operator, as network-changed.md has it.

Not the public IPv6 prefix: with many providers it is another one every day, and with
it there would be six new neighbours every day. If two networks do look alike, the same
six see us in both; without a name that would be so in all networks at once. Whether
Android gives the route without the permission for the location: [TV], emulator, P7.2.

**After sleep:** if the phone slept for more than two minutes, `network.changed` with
the same name, and `Node::network_changed`. The tunnels are dead by then, and the router
begins at once, with the same six neighbours.

Not needed: another way to encrypt, to store, to send. Not in this phase: a backup of
the profile (AC-P11-D04).

## 5. To stay alive

| What Android does | What we do | Checked |
|---|---|---|
| ends what is not in the foreground | `CoreService` is, with a notification that says how things stand; type `specialUse` (R-4). It starts with the app and at boot, once the phone has been unlocked: before that nobody can read the profile's files | emulator |
| cuts off network and wake locks when the phone lies still (Doze), and does not let a service start again from the background | asks at the first start to be left out of both, and says why; without it INIM works while the phone is in use, and says that too. How much of it already holds for a service in the foreground: [TV] | emulator, `deviceidle force-idle`; tablet |
| puts the processor to sleep | a wake lock as long as there is a network. That is what costs battery. What else would do (waking every nine minutes, before tunnels end) is measured (§8) and not guessed | tablet |
| ends the process all the same, by the maker's own rules | when INIM is there again it says from when to when it was gone, and why if Android tells, and leads to the page of this maker's settings. A heartbeat in the profile shows the gap | emulator (killed), tablet |
| changes the network | N5 | emulator: Wi-Fi off, mobile data on |
| updates the app | the service starts again by itself; the database goes on (one-way migrations) | emulator: an older APK, then this one |

**What a phone cannot promise is said in the app:** a text that comes while INIM is
not running waits at its author's and arrives when both are there again (spec §14.3).

## 6. What the user sees, and what leaves the app

- **First start.** What INIM is, in three sentences. A new identity, or an `nsec` one
  has, with the warning of §5.1. A name for others, if one wants. May people who know
  my npub ask me? ("yes" preselected, AC-P7-D01). How it is opened (below). What
  others can see when INIM goes into the network for the first time: it asks the
  reseed servers over the ordinary internet, once; a file or a proxy does instead.
  Until here nothing has been made and nothing sent: with the last page comes the
  profile, and with the profile the router, as with `inimd` today. Then the two
  permissions, notifications and battery, each with its reason.
- **How it is opened.** Preselected: by the phone itself. The key lies in the
  hardware and works as soon as the phone was unlocked once after a restart, so
  messages arrive while nobody looks. Whether the *screens* ask for the finger or the
  PIN is a question of its own, asked at the same place. Instead: a passphrase at every
  start of the service, for whoever wants nothing to be readable without them; then
  nothing arrives until it was typed, and the app says so.
- **Notifications.** Preselected: who has written and how many, not what. The text
  would go through the system, to a watch, to every app that may read notifications
  and into Android's history of them, all outside the encrypted database. One setting
  adds the text, another takes the name away. On the locked screen: "a new message".
  An answer can be written there, with a key, so it goes once.
- **QR.** Shown by the app, with the time it has left. Read by the app itself, off the
  camera or a picture, without a service of Google's: a phone's own camera app may
  show its maker what it reads, and an invitation is a key. What was read is shown
  (`invite.preview`) and used after a yes.
- **What others wrote** is shown as in `inim`: characters nobody sees are written out,
  names nobody has checked are marked, a link in a text opens nothing by itself.
- **Nothing gets out by the way:** no backup of the app's files by Android, no text in
  what a screen gives the system to keep, no learning by the keyboard, `nsec` and
  invitations marked as secret in the clipboard, no picture of the screens that show
  them.
- **Recovery (D09).** The `nsec` can be shown, and written down, after a warning what
  it is. With it one begins anew elsewhere: the same person, but no conversations and
  no contacts, as spec §9.5 has it; the app says it before and after, and offers to
  look for people by their npub. If the system's key is gone (it happens after an
  update or a repair), the second way in opens the profile (N2). Without one it is
  lost, and that is said and not hidden behind an error.
- **Russian and English** from the first version on. The core gives codes and
  reasons, the app the sentences: a test holds the API's tables against both
  languages, so nothing is ever said by its code. Large letters, TalkBack, a phone
  and a tablet: list and conversation beside each other where there is room.

Libraries: Kotlin, Compose with Material 3, `kotlinx.serialization`, CameraX, ZXing
(Apache 2.0, plain Java) for QR. Nothing of Google Play. minSdk 26 as in the
specification, compiled against 37, target 36 at first.

## 7. Steps

| Step | What | Needs | Register |
|---|---|---|---|
| **P7.1 the core as a library** | N1, N2, N3, N4, N5, N6, N10, N11, and N7 as far as it is `inimd`'s | nothing of Android; can begin after P6.7 | |
| **P7.2 an app that lives** | `crates/inim-android`, `android/`: three processes, the API in Kotlin, a page with the state and one for measuring (§8); workflow `android`, which builds the APK. **The first build in which the app starts the router** | P7.1; N7, N8, N12 (the first expert) | part of D07 |
| **E-8 on the owner's tablet** | §8. No patch: the APK of P7.2, a few nights, one file. The defaults it chooses come with the next patch | P7.2 is green; the criteria are in the matrix; the owner's tablet | **AC-P1-E08; then the gate of Phase 1, AC-P1-G04** (the first expert) |
| **P7.3 first start, state, lock** | §6 | the owner has chosen how it looks (§11) | D01, D05, D07 |
| **P7.4 people** | QR, invitations, requests, contacts, names, digits to compare | | D02, D03 |
| **P7.5 conversations** | list, conversation, drafts, reading | | D04 |
| **P7.6 notifications** | | | D06 |
| **P7.7 transit, recovery** | N9; `nsec`, beginning anew | E-8; the first expert on N9 | D08, D09, AC-T-27 |
| **P7.8 for others** | an APK that anybody can build to the same byte, signed by the owner's key | | spec §10.1 |

The screens come in the order in which a person meets them, so after each patch there
is something to try. Nothing waits for E-8 but its own rows, the gate and P7.7: while
the tablet measures, P7.3 is written. The patches of Phase 9 do not wait for these, nor
these for them.

## 8. E-8: what INIM costs on a tablet

**Measured in the app itself**, not in a terminal: only there do the rules of Android
hold that the app will live under. The APK is built by CI; nothing is built or tested on
the tablet. It is also the first time that the router of F-10 runs on Android at all.

**What the owner does.** Installs the APK, opens the page "Measuring" (in Russian),
allows notifications and battery, presses "Begin", pulls the plug and leaves the tablet
alone overnight. The app goes through its list by itself, stops below 30 % of the
battery and goes on when it was charged and unplugged again. What it has found is
written down as it goes, so nothing is lost if it ends. At the end "Save the report"
puts **one file** into Downloads, and that is sent to us.

**What is tried**, one after the other:

| # | Router | Processor held awake | Tunnels of the lane, in and out | Transit | Answers |
|---|---|---|---|---|---|
| 0a | off; only the service runs | no | – | – | what the tablet uses by itself. **The limit counts from here** |
| 0b | off | yes | – | – | what it costs to hold the processor awake and nothing else: against 0a it says whether waking every nine minutes would be worth it |
| 1 | hidden, as a phone's is | yes | 5 and 5, as on a computer today | off | what INIM costs if nothing is changed |
| 2 | hidden | yes | 3 and 3 | off | what fewer tunnels save |
| 3 | hidden | yes | 2 and 2 | off | the same |
| 4 | seen by all | yes | 3 and 3 | on, 20 % | what relaying costs; then off again, while the tunnels of others still run (F-6 §2.3 leaves it to E-8 whether they have to be cut when charging ends) |

One lane, three hops. A profile is made for it and thrown away after it. An hour each,
two for setting 4, since others find a new router slowly: the whole list in one night of
seven hours, and **in the second night backwards**, for a battery does not empty evenly.
That takes a tablet that counts its charge in mAh, which is seen in the first minutes.
One that knows only per cent, and on a large battery that is a hundred mAh and more at
a time, needs six hours for each setting; the page says then how many nights that will
be.

**What is written down, every minute:**

| | From |
|---|---|
| battery: charge in mAh, per cent, current, temperature, plugged in or not | `BatteryManager` |
| how long the processor was awake | `uptimeMillis` against `elapsedRealtime` |
| memory and processor time of each of the three processes | `ActivityManager`, `/proc` |
| traffic, of the app as Android counts it and of the router as it does | `TrafficStats`; N12 |
| tunnels of others, neighbours, routers known | `transit.get` |
| tunnels of our own, in and out, asked for every five seconds; how long there was none in one of the two directions | N12 |
| screen on or off, kind of network, Doze, each start and end of a process with its reason | Android |

In 0a nothing may wake the tablet for this: there is a row at the beginning, one at the
end, for which an alarm is set, and one whenever it is awake anyway.

In the file are the tablet's model, Android's version, the commit of the APK and these
numbers. **No name, npub, address, name of a network or identity of a router:** it can
be sent by any way. What comes into this repository are the numbers, not whose tablet
or which.

**What a default may cost** (the first expert and I, before the first night; the row in
`p7-test-matrix.md` comes with P7.2):

- **battery: 50 mAh an hour above 0a.** Not per cent: that is what 1 % is on a phone
  with 5 000 mAh, and it is for phones that we choose;
- memory: 150 MB for `:core` and `:router` together;
- **among 1, 2 and 3 the cheapest is taken with which the lane was without a working
  tunnel for no more than 0.5 % of the time**, counted from its first one on. Otherwise
  2 and 2 would win even if it kept breaking. (Half a per cent of an hour is 18
  seconds: hence the five seconds above.)

If none stays below the limit, that is the result, and waking every nine minutes is
tried next. The first expert then makes a way to do that without another identity of
the router each time.

**What E-8 does not show:** what INIM costs in a mobile network. It is measured over
Wi-Fi, and a phone's radio uses more.

In CI the emulator goes through the same list in ten minutes, so the page and the file
are known to work before the owner sees them.

## 9. What CI checks without a tablet

| Level | What runs | What it shows |
|---|---|---|
| Rust (job `core`) | the library with a router, a key and a network that the test plays: the code the phone runs, on Linux | N1 … N10, a restart of the router with the profile open, asleep and awake, a key that is gone |
| Kotlin on the JVM | the client and what each screen would show, against a **real `inimd`** with contacts who answer (N11) over its socket | every call the app makes is one the API has; what is shown after a restart, a gap, a refusal |
| Pictures | every screen in both languages, light and dark, phone and tablet, letters twice as large, drawn without Android | whoever changes one sees it; the owner looks at them without installing anything |
| Emulator, Android 8 and 17 | the APK as it would be given out: boot, the three processes, the key of the system, each process killed, Doze, another network, a notification and an answer to it, an update. With the screens put aside and in Doze `:router` is never more ready to be ended than `:core` (`oom_score_adj` of both) | D07, D06 |
| Emulator and `inimd`, over the stand's routers | the app meets somebody by a QR picture and writes with him, with a router of its own that is hidden, through real tunnels | AC-MVP-01 and 02 with a phone at one end |
| The APK | the permissions and nothing beyond them; nothing open to other apps but the start page and `inim:`; no library of Google Play; 16 KB pages; built twice, the same to the byte | spec §10.1 |

The routers of the stand listen on the machine's own address and speak NTCP2 alone
(`e1-stand.sh`), so `adb reverse` can bring their ports into the emulator. [TV] in P7.2.

**What only the tablet can say:** battery (§8), the maker's own rules, a real mobile
network, the camera, the hardware key.

## 10. What the experts have answered

The first, 2026-12-30:

| Asked | Answer |
|---|---|
| Three processes | yes. P7.2 shows that Android does not end `:router` before `:core` |
| The router's sockets (N7), x86-64 (N8), our own tunnels and bytes (N12) | yes, one patch of the fork after E13.3 |
| E-8 | the limit in mAh; a second zero without the processor held awake; a default has to keep its tunnels; the second night backwards; that a mobile network is not measured (§8) |
| The name of a network | no permission for the location; what it is made of: §4 |
| After sleep | no command of its own: `network.changed` with the same name (§4) |
| A stand with NTCP2 alone | it is so already |

The second, the same day:

| Asked | Answer |
|---|---|
| Does the node suffer when a hundred things are due at once after hours of sleep? | no. Measured on the simulated network: a hundred contacts, each had a text from the phone waiting and wrote one while it slept for eight hours. The first call after that took 50 ms, nothing was refused, all 200 texts were there after half a second. There the tunnels live at once; on a phone it takes until they do, and the first datagrams may be lost and go again |
| The last text of each contact (N4) | nothing to add in the node: `messages_page` from the end, one row, without what INIM's programs write each other. `messages.list` reads by the same, so the two agree |

## 11. What is the owner's to decide, and when

| | When |
|---|---|
| How it looks: two or three designs as pictures, on a phone and on the tablet; with it the name under the icon and the icon | before P7.3; P7.1 and P7.2 do not wait |
| Whether to register with Google as a developer (R-14): to show an ID to Google, or to have users go the longer way. INIM can be given out without | before the first version for others, not now |

## 12. Not in this phase

Groups (Phase 8), files and voice messages (Phase 9), services and web pages, a backup
(Phase 11), several profiles in one app, agents on the phone, the wake-up service
(ADR-017).
