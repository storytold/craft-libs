# craft-guard

Limits for work that can take a large part of a computer's memory, such as an AI model. `craft` has it as `craft::guard`
with the feature `guard`.

## The budget

`Budget::new` works out what a job may use of the free memory. `Budget::admit` compares it with what the job needs, and
gives the limits for the job or a `Refused` with the reason. Call them before anything is loaded.

```rust
use craft_guard::{Budget, CardMemory, Machine, Need};
use std::time::Duration;

let gb = 1_000_000_000;
let machine = Machine { total: 32 * gb, free: 20 * gb };
let budget = Budget::new(Some(machine), CardMemory::Shared)?;
let limits = budget.admit(Need { card: 4 * gb, host: gb }, Duration::from_secs(120))?;
assert_eq!(limits.process, budget.computer);
# Ok::<(), craft_guard::Refused>(())
```

`Machine::read` gives the installed and the free memory. It gives `None` when the system does not say, and
`Budget::new` refuses every job then.

## The worker

`work` starts a program, gives it an input and measures it ten times a second. It returns an `End`:

| `End` | Meaning |
|---|---|
| `Exit`, `Signal` | The process ended by itself |
| `Stopped` | The caller's `stop` gave `true` |
| `TimeUp`, `Quiet` | It took longer than `Limits::time`, or gave nothing for `Limits::quiet` |
| `TooBig` | It used more than `Limits::process` bytes |
| `LittleFree` | The computer has too little free memory |
| `Dropped` | The free memory of the computer dropped by more than `Limits::computer` |

`End::reason` gives the text for a person. `run` does the same for a program that prints lines, and `capture` gives the
output of a short helper program.

The program that `work` starts calls `Worker::enter_with`, which reads the input, for example with `read_head`. From
then on the process also watches its own memory, and ends when its parent is gone. It gives results with `Worker::give`.

The input of a program that `work` or `run` starts stays open while the program runs. Read only what belongs to the
input, as `read_head` does with the length in front of it. A read to the end, such as `read_to_end`, waits until the
program is ended at its time limit.

When the process exits successfully and its output cannot be read to the end, `work` and `run` give an error and
`capture` gives `None`. A process that it leaves behind with the same output open has this effect too.

After a successful exit `work` also waits until the function that writes the input returns, and gives its error. It waits
for what is left of the time limit, two seconds at least, or until `stop` gives `true`.

## Systems

| | Memory of a process | How a process is held to its limit |
|---|---|---|
| Linux | Resident memory | By the parent and by itself |
| macOS | The footprint, which includes graphics memory | By the parent and by itself |
| Windows | Committed memory | By the parent, by itself and by a job object |

Other Unix systems give no memory readings, so only the times are watched there. The crate is empty on the web.

`free_space` gives the free bytes of a disk. `Ledger`, `elements`, `count` and `read_text` check a size before memory is
allocated for it.
