# The API of INIM, version 1

What programs can ask of `inimd`: the names, what they take and what they
answer. How to work with it: [the guide for agents](../agent-guide.md). Why it
is as it is: [ADR-015](../adr/ADR-015-agent-api.md).

| File | What it is |
|---|---|
| [openrpc.json](openrpc.json) | the whole API as an [OpenRPC](https://spec.open-rpc.org) 1.3.2 document: methods, parameters, answers, events (`x-events`), errors, the reasons of refusals (`x-reasons`), and the rules (`x-rules`). It is what `describe` answers, to the byte. The schemas use only what JSON Schema Draft 7 and 2020-12 have in common |
| [v1.txt](v1.txt) | what version 1 promises, a line for each: "this method there is", "this field is always there", "this may be null" |

Both are made of the tables in `crates/inim-ipc/src/api.rs`, and tests compare
them. In a debug build every answer, event and error is held against the tables
as well, so every test of `inimd` is a test of the schema.

## What may change

**Nothing that version 1 promises goes, and nothing changes its meaning.** A
line that is in `v1.txt` stays there. These may be added, without another
version:

- methods, and events;
- parameters that need not be given;
- fields of answers and events;
- words where a field holds one of several words, error codes, and reasons;
- agents to what was the owner's alone: another method that a right opens, another
  event that comes with it.

So a program passes over what it does not know. `inimd` does the opposite: a
parameter that it does not know is refused, and with it the whole call, so that
nobody believes to have asked for something that was not heard.

Texts for people (`message` of an error, the summaries) and what the document
marks as open (`info` for the owner) are no promise.

Another version is another number in `hello`: a program that says
`api_version: 1` either gets version 1 or is told `unsupported`.

## Adding something

1. Add it to the tables in `crates/inim-ipc/src/api.rs`: a method to `METHODS`,
   an event to `EVENTS`, a reason to `REASONS`, a word to its list. In
   `crates/inim-ipc/src/agents.rs` stands who may call a method (`need`) and who
   is told of an event (`told`).
2. Write the files:

   ```sh
   INIM_WRITE_API=1 cargo test -p inim-ipc -p inim-mcp
   ```

   It also writes the tables of errors and of tools in the guide.
3. Look at the difference of `v1.txt`: it may only have grown, but for a line
   that ends in `for owner` and made room for one that names a right. The test
   refuses to write a file that lacks any other line it had. Until the first
   release a line can be taken out by hand; after it, never.
4. Let a test see it: `sf6_every_answer` fails as long as a field in the table
   is in no answer, `sf6_every_event` as long as an event is in no node.
5. A method that agents may call, or a parameter of one that is a tool, is also
   a question for `inim-mcp`: `mc4_the_tools` asks for a tool, or for a line
   that says why there is none.
