# Runner protocol, version 1

A runner is an optional program on the same computer that does jobs for the Craft apps. It is a server
of [`craft-ipc`](../ipc/PROTOCOL.md): local sockets or named pipes, a token, an instance record. This page has the
methods that a runner adds. The types are in `craft_runner::protocol`, and
`tests/fixtures/protocol-v1.json` has an example of each message.

## Finding a runner

A runner lists `runner` in the `caps` of its instance record. An app connects to the running program that
lists it, whatever its name is, and to the one that was started last if there are several. A runner also
takes pictures (`caps` has `pictures`, section 6.1 of the `craft-ipc` protocol).

## Rules

- A request names a job type. It never names a model or a service.
- A result says which model or service did the work, and whether anything left the computer.
- A reader ignores fields, job types and kinds of missing things that it does not know.
- `model.install` and `model.remove` are for an action of a person. Scripts, plug-ins and AI agents must not
  reach them, so an app does not offer them as commands of its automation interface.

## Methods

Each request is one line on the control connection, and each reply comes at once. A reply never waits for a job.

| Method | Parameters | Result |
|---|---|---|
| `runner.capabilities` | `{"protocol":{"min","max"}}` | `{"protocol","jobs":[{"job","ready","missing":[{"what","id","message"}]}]}` |
| `job.start` | `{"job":"segment","picture","prompt"}` | `{"id"}` |
| `job.progress` | `{"id"}` | `{"state","fraction","error"}` |
| `job.result` | `{"id"}` | `{"origin":{"model","service","left_computer"},"output"}` |
| `job.cancel` | `{"id"}` | `{}` |
| `model.list` | `{}` | `{"models":[{"id","name","installed","jobs","download_bytes","license"}]}` |
| `model.install` | `{"model"}` | `{"id"}` of a job |
| `model.remove` | `{"model"}` | `{}` |

### `runner.capabilities`

An app calls this first on each connection, with the oldest and the newest protocol version it speaks. The
runner answers with the newest version that both speak, or with the error `protocol_unsupported` and
`{"server_min","server_max"}` in `data`.

`jobs` has every job type of the runner. A job type that is not ready lists what is missing. `what` is `model`
for a model that `model.install` can install. `id` and `message` are optional.

### Jobs

`state` is `waiting`, `running`, `done`, `failed` or `canceled`. `fraction` is from 0 to 1 and is absent when the runner
cannot tell. An app treats a number outside that range as absent. `error` is a text in English for a person.

- Another program cannot guess the id of a job.
- The runner keeps a job that has ended until `job.cancel`, or until its picture closes.
- `job.cancel` ends a job that goes on, and releases one that has ended.
- A job with a picture ends when the picture closes. That is also when the app's control connection ends.
- An installation has no picture. It goes on until it is done or canceled, also when the app ends.

### `segment`

`picture` is the ticket of `picture.open`. The picture is `rgba8_premul` and has arrived before `job.start`. `prompt` is
exactly one of these, and a request with both or with neither is `bad_params`:

- `{"clicks":[{"x","y","include"}]}`: 1 to 256 points in pixels from the top left corner, none outside the
  picture, and at least one with `include` `true`.
- `{"description":"red car"}`: a text of 1 to 1024 bytes that is not only spaces.

The result's `origin` must give a nonempty `model` or `service` name.
The output is `{"job":"segment","w","h"}` with the size of the picture. The app gets the mask on a bulk connection of
the picture's ticket, with the job's id as the `id` of the result. Its format is `gray8` and its `stride` is `w`.
A pixel is 255 inside the object and 0 outside, with the values between on the edge.

## Errors

An error is an object with `code`, `message` and `data`, as in section 7 of the `craft-ipc` protocol.

| Code | Meaning |
|---|---|
| `protocol_unsupported` | The two programs have no protocol version in common. |
| `not_ready` | The job cannot start now. `runner.capabilities` tells what is missing. |
| `bad_params` | The request is not valid, or it names a job type, job, picture or model that the runner does not have. |
| `unknown_method` | The runner does not have the method. |

## Versions

A new method, an optional field, a job type or a kind of missing thing does not change the protocol version. A
field that is removed or gets another meaning does.
