# A message nobody answers (fork patch `0037`)

L1 (first expert), 2026-12-27. What a router does when a message of ours, or one
for us, ends somewhere on its way. For every destination of ours; T1 and T2
of §3 begin on their own only on a hidden router. After [network-changed.md](network-changed.md)
(`0035`).

## 1. What was open

Three faults, each with its cause in the logs.

| | Where | What happened |
|---|---|---|
| Q1 | row HD2, local run of 2026-12-27; reproduced in §7 | Bob's connections end and are opened again. A neighbour of his that runs i2pd 2.61.0 or 3.0.x may go on sending to the connection that has ended: one tunnel that has carried a single message keeps it (`TunnelTransportSender::m_PendingTransport` holds the session, every other tunnel's `m_CurrentTransport` finds it alive), and all that comes through his tunnels there is lost. His router noticed at the second usual test that failed, after 20 to 30 s, and those who write to him later still |
| Q2 | the same logs | Alice sent the text six times in 50 s, always through the same one of Bob's two tunnels. Her router chose another way after four requests for an acknowledgement had been lost, or after two minutes. Messages are rare here, so it was mostly the two minutes |
| Q3 | row HD4, run [52160710655](https://github.com/kidulinim/inim/actions/runs/52160710655) (P5.4, `353ee1e`) | Bob came into another network and told nobody. `0035` sends the new LeaseSet to those he has talked with lately, through a tunnel of theirs; the LeaseSet of hers that he had had ended four seconds before, and then he sent nothing. She had a later one of his than he of hers, still good for eight minutes, and went on sending to where he had been. A text to him did not arrive in three minutes |

Q3 needs no bad luck: whoever writes first after some minutes of silence tells
the other his LeaseSet and gets none back (the answer to a new session carries
one only when it has changed since). When he then moves, it is as in the run.
The row had passed before because it came some seconds earlier.

## 2. The sender

`I2CPDestination`, for each remote destination.

| | Rule | Why |
|---|---|---|
| S1 | Nothing has come from there since a message went, and 0.95 s have passed: the next one goes another way, through another tunnel of theirs and another one of ours, if there are others | a node of ours sends again after a second at the earliest (`TIMEOUT_MIN_MS` in `inim-node`), and only because there was no answer. The second attempt is worth more on another way, wherever the first one ended |
| S2 | The same when something came, but not the acknowledgement asked for four seconds ago; it is asked for every 5.1 s and not every 12.1 s | what comes from there may be the same text again, because our answer to it is what gets lost |
| S3 | A new session does not begin with the way the one before was silent on | |
| S4 | No answer through two ways and for three seconds: the present LeaseSet is asked for, although the one we have is still good; once in 30 s | they may have moved, and what they told us of it is lost. This alone mends Q3 from the sender's side |
| S5 | A LeaseSet a floodfill gives does not replace a later one we have | it is asked for now while there is one, and floodfills get it up to 20 s after we do |

Nothing more is sent for S1; S2 costs one tunnel message of an acknowledgement for
a text when texts are more than five seconds apart, as a rule none, since the
answer of the node carries it.

## 3. Our own tunnels

`TunnelPool`.

| | Rule | Why |
|---|---|---|
| T1 | A hidden router has a new session with a neighbour: every inbound tunnel that ends there is asked at once, by two messages through two of our outbound tunnels | also after a restart of the neighbour, which knows nothing of the tunnel then |
| T2 | No answer in four seconds: the tunnel is *silent*. It is not in the LeaseSet, no reply is asked for through it, and another one is built. If there is no other one it stays in the LeaseSet | |
| T3 | Any answer later, to these two or to a usual test, ends that | a slow way costs one tunnel more, nothing else |
| T4 | Whoever talks with us gets the new LeaseSet at once (`0035`'s way) | they have the one with the silent tunnel |
| T5 | S4's moment: all inbound tunnels of that destination are asked in the same way, whatever router it is | nobody answers us, or the answers are lost on their way to us: any hop of a tunnel may be gone |
| T6 | At T1 only destinations somebody has talked with in the last two minutes ask at once, and the exploratory pool; one with `inim.quietMove` never does. For the others the usual tests stay as they were | tunnels of all our destinations end at the same six neighbours. With new LeaseSets of all of them in the same second, whoever sees two knows that they belong together ([network-changed.md](network-changed.md) §3a) |

## 4. After a move

`LeaseSetDestination::PushLeaseSetTo`: when the LeaseSet of theirs that we have
has ended, theirs is asked for and ours sent then. It is asked for as for any
message to them: by its blinded key, through tunnels.

## 5. Who sees what

| Who | Sees |
|---|---|
| A floodfill | a question for a LeaseSet it is asked for anyway when a message goes there after ten minutes; now also when nobody answers, once in 30 s at most, and after a move by those who have talked lately |
| Those who write to us | which tunnels of ours have fallen silent: they are missing from the LeaseSet, as after a usual test |
| A neighbour that is silent on purpose | that its tunnels are replaced after some seconds, not after half a minute |

## 6. Criteria

Fixed before the first CI run.

| Row | |
|---|---|
| SP1 … SP6 (`test-silent-path`, both images) | S1 to S4, T5: the same way while there are answers, another one after 0.95 s and not before, with one tunnel of theirs, with one each; a new session; the LeaseSet asked for after two ways and three seconds, once |
| SP7 … SP11 | T1 to T4, T6: whom is asked, through what; nothing to ask through; silent, replaced, out of the LeaseSet; the last one stays in; a late answer; who does not ask |
| SP12 | S5 |
| HD2 | as it was: a text each way within 20 s after his connections ended |
| HD4 (`p4`, part `hidden`) | "home" comes 60 s after the last text and not 30 s, so that the LeaseSet of hers that he has has ended: Q3 every time, not by chance. A text to him, who writes nothing, within 60 s |
| HD5 | six of his neighbours, one after another: all his connections end, and on the new one to that neighbour nothing comes back after its greeting. A text each way within 20 s each time, then ten each way and a long one |

## 7. Results of the patch, before CI

Machine: 2 cores, loopback, 27 and 28 December 2026, `inimd` of P5.4
(`353ee1e`), the network of `hr1`. Before: the router of `0036`.

Seconds until a text to Bob was there, his connections ended at the moment it was
written, 14 times in each run (to Alice it was 0.6 s, before and after):

| What his neighbours do | Before: median, longest, over 20 s | After |
|---|---|---|
| All eight keep the session that has ended (i2pd 3.0.0.1 with Q1 made certain) | 46.4, 156.9, 7 of 14 | 4.6, 9.3, none |
| Half of them, in turn, are silent from the first moment | 52.8, 154.6, 9 of 14 | 9.2, 14.3, none |
| Half of them, in turn, are silent after 1.5 s, when T1 has had its answers | 1.6, over 180, 2 of 14 | 1.6, 9.7, none |

Q3 made on purpose: Bob writes first after 500 s of silence, moves after 625 s
and says nothing. A text to him was there after **374 s** before, when her copy of
his LeaseSet had ended, and after **17.7 s** now, of which 16 are his own (a
Destination nobody has talked with for two minutes comes back at a random time
within a minute). In the logs both ways of mending it work: she asked after 4 s, he
asked for hers and sent his at once when his tunnels were there.

The first row of the table and Q3 were measured before T5 was there. T5 came from
a run in which all three of Bob's tunnels were silent at once, half a second after
T1's questions had been answered: a text took 38 s, and he had known for most of
that time that nobody answered him.

| | |
|---|---|
| Part `hidden` | two runs of the final code, all rows passed: HD2 0.1 to 6.3 s; HD4 "home" 3.0 s both times, after a silence 19 and 26 s; HD5 0.1 to 4.8 s. The router of `0036` with the same HD4, two runs: "home" failed both times (no text in 60 s), after a silence 49 and 95 s. HD5 as it is passes with it too: one silent neighbour of six seldom has the way in use. What tells the two apart is the table above and SP1 … SP11 |
| Faults put into the code, one at a time | 31, 30 of them found by SP1 … SP12. The one that is not (every tunnel is asked through the same two of ours) changes only who carries the questions |
| Unit tests, both images, a clean clone with all 32 patches | 62 of 62 |
| All other parts of `p4` and all stand modes of the fork, `hr1` with them | passed |
