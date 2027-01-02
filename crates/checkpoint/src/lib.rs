//! Reading the weights out of a PyTorch checkpoint (`torch.save` of a model's `state_dict`, or of a training
//! checkpoint that holds one under `"state_dict"`), without Python: named float32 tensors with their shapes.
//!
//! The file is a zip: `<name>/data.pkl` is a Python pickle that describes the objects, and `<name>/data/<key>` holds the
//! raw numbers of each tensor's storage. A pickle is a little program for a stack machine that can call any Python
//! function it names, so it is never *run* here: a `Machine` understands the opcodes of the pickle protocols `torch.save`
//! writes (2 to 5) and builds plain data from them. The only "calls" it understands are the three that make a
//! `state_dict` (`collections.OrderedDict()`, `torch._utils._rebuild_tensor_v2(...)` and `_rebuild_parameter`); every
//! other name becomes an opaque value that nothing reads. Storages are only ever named (a persistent id), never
//! loaded by the pickle.
//!
//! An opcode outside that set refuses the whole checkpoint, even where it only builds metadata beside the
//! `state_dict` (training state, hyper-parameters): the reader would rather say no than guess at what it skipped.
//!
//! Format sources: the pickle opcodes are documented in CPython's `Lib/pickletools.py` (protocol descriptions) and
//! PEP 307 / PEP 3154; the checkpoint layout is that of PyTorch's documented `torch.save` zip format ("Saving and
//! loading tensors", serialization notes). It is a stranger's file: every length is checked, the machine's work is
//! bounded, the archive is read through `craft-zip`, and a malformed file is an error.
//!
//! What a caller does with the tensors (which model they belong to, whether its terms allow using them, where it runs)
//! is the caller's.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::collections::HashMap;
use std::io::{Read, Seek};
use std::path::Path;

use craft_zip::{SeekableArchive, SeekableLimits};

/// Largest pickle (the description, not the numbers) read.
const MAX_PICKLE: u64 = 64 << 20;
/// Largest storage file and all the weights read together.
const MAX_STORAGE: u64 = 1 << 30;
/// Most opcodes, stack entries, memo entries and container items the machine handles.
const MAX_STEPS: usize = 20_000_000;
const MAX_STACK: usize = 1 << 20;
const MAX_MEMO: usize = 1 << 22;
const MAX_ITEMS: usize = 1 << 24;
/// Most bytes set aside for dictionaries and lists and what their items hold, and for tuples as they are made: each
/// dictionary or list is kept until the description is read, even once nothing refers to it, and one that holds a single
/// item has room for several.
const MAX_RETAINED: usize = 256 << 20;
/// Bytes charged for an empty dictionary or list, and for each item put in one: the most a container that doubles as it
/// grows sets aside for it (a key index also keeps some of its slots free).
const DICT: usize = 2 * (size_of::<Vec<(Value, Value)>>() + size_of::<HashMap<String, usize>>());
const DICT_ITEM: usize = 2 * size_of::<(Value, Value)>() + 3 * (size_of::<(String, usize)>() + 1);
const LIST: usize = 2 * size_of::<Vec<Value>>();
const LIST_ITEM: usize = 2 * size_of::<Value>();
/// Bytes charged for remembering what a storage was declared as.
const STORAGE: usize = 3 * (size_of::<(String, (String, String, usize))>() + 1);
/// Items charged on top when a container gets its first: it makes room for four at once.
const FIRST: usize = 2;
/// Most dimensions a tensor may have.
const MAX_DIMS: usize = 8;
/// Most files the archive may list (a checkpoint has one per storage, plus a few).
const MAX_FILES: u64 = 65_535;
/// Most bytes of the archive's list of files.
const MAX_DIRECTORY: u64 = 1 << 20;
/// Deepest nesting of tuples (a state dict needs three): values are dropped and compared recursively.
const MAX_DEPTH: u16 = 32;
/// Most bytes the memo and `DUP` may copy in all: a reference to a long string or tuple is a copy of it.
const MAX_COPIED: usize = 256 << 20;

#[derive(Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error("the checkpoint could not be read: {0}")]
    Archive(String),
    #[error("not a usable PyTorch checkpoint: {0}")]
    Format(String),
}

fn format<T>(why: impl Into<String>) -> Result<T, Error> {
    Err(Error::Format(why.into()))
}

/// One tensor of a state dict: its shape (outermost first) and its numbers in row-major order.
#[derive(Clone, Debug, PartialEq)]
pub struct Tensor {
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
}

/// The tensors of a model, by their `state_dict` names.
pub type StateDict = HashMap<String, Tensor>;

/// A value the pickle builds. Dictionaries and lists live in the machine's arena (so that changes made through one
/// reference are seen through all), everything else is held by value.
#[derive(Clone, Debug, PartialEq)]
enum Value {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Bytes,
    /// Items, and how deeply tuples are nested in it (1: no tuple inside).
    Tuple(Vec<Value>, u16),
    Dict(usize),
    List(usize),
    /// A name the pickle refers to (`module`, `name`); never looked up.
    Global(String, String),
    /// `('storage', torch.FloatStorage, key, location, numel)`: float32 numbers in `data/<key>`.
    Storage {
        key: String,
        numel: usize,
        float: bool,
    },
    TensorRef {
        storage: Box<Value>,
        offset: usize,
        size: Vec<usize>,
        stride: Vec<usize>,
    },
    /// Anything else (an object of a class we do not know, the result of a call we do not make).
    Opaque,
    Mark,
}

struct Machine<'a> {
    code: &'a [u8],
    at: usize,
    stack: Vec<Value>,
    memo: HashMap<u32, Value>,
    dicts: Vec<Vec<(Value, Value)>>,
    /// Where each text key of each dictionary is, so that setting it again replaces its value.
    keys: Vec<HashMap<String, usize>>,
    lists: Vec<Vec<Value>>,
    /// What each storage was first declared as: its class (module and name) and how many numbers it holds.
    storages: HashMap<String, (String, String, usize)>,
    items: usize,
    /// Bytes copied by memo references and `DUP` so far.
    copied: usize,
    /// Bytes charged for dictionaries and lists so far.
    retained: usize,
}

/// Charge `bytes` to the budget of dictionaries, lists and tuples, before they are set aside.
fn retain(retained: &mut usize, bytes: usize) -> Result<(), Error> {
    *retained = retained.saturating_add(bytes);
    if *retained > MAX_RETAINED { format("the description's dictionaries, lists and tuples take too much memory") } else { Ok(()) }
}

/// About how many bytes a copy of `v` takes: the value itself, and what it holds on the heap (dictionaries and lists are
/// shared, not copied).
fn cost(v: &Value) -> usize {
    let base = std::mem::size_of::<Value>();
    base + match v {
        Value::Str(s) => s.len(),
        Value::Global(m, n) => m.len() + n.len(),
        Value::Tuple(items, _) => items.iter().map(cost).sum::<usize>(),
        Value::Storage { key, .. } => key.len(),
        Value::TensorRef { storage, size, stride, .. } => cost(storage) + 8 * (size.len() + stride.len()),
        _ => 0,
    }
}

/// The bytes `v` holds on the heap, beside the slot it is kept in.
fn held(v: &Value) -> usize {
    cost(v).saturating_sub(size_of::<Value>())
}

impl<'a> Machine<'a> {
    fn new(code: &'a [u8]) -> Self {
        Machine {
            code,
            at: 0,
            stack: Vec::new(),
            memo: HashMap::new(),
            dicts: Vec::new(),
            keys: Vec::new(),
            lists: Vec::new(),
            storages: HashMap::new(),
            items: 0,
            copied: 0,
            retained: 0,
        }
    }

    /// A tuple of the stack's entries from `from` up, taken off it. Refused when tuples are nested too deeply.
    fn tuple(&mut self, from: usize) -> Result<Value, Error> {
        retain(&mut self.retained, self.stack.len().saturating_sub(from).saturating_mul(size_of::<Value>()))?;
        let items = self.stack.split_off(from);
        let inner = items.iter().map(|v| if let Value::Tuple(_, d) = v { *d } else { 0 }).max().unwrap_or(0);
        if inner >= MAX_DEPTH {
            return format("tuples are nested too deeply");
        }
        Ok(Value::Tuple(items, inner + 1))
    }

    /// Count a copy of `bytes` against [`MAX_COPIED`], before it is made.
    fn charge(&mut self, bytes: usize) -> Result<(), Error> {
        self.copied = self.copied.saturating_add(bytes);
        if self.copied > MAX_COPIED { format("the description copies too much") } else { Ok(()) }
    }

    /// A copy of the top of the stack, counted first.
    fn copy_top(&mut self) -> Result<Value, Error> {
        let c = cost(self.top()?);
        self.charge(c)?;
        Ok(self.top()?.clone())
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.code.len());
        let Some(end) = end else { return format("the description is cut short") };
        let s = self.code.get(self.at..end).ok_or_else(|| Error::Format("the description is cut short".into()))?;
        self.at = end;
        Ok(s)
    }

    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?.first().copied().unwrap_or(0))
    }

    fn le<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        self.take(N)?.try_into().map_err(|_| Error::Format("the description is cut short".into()))
    }

    fn len32(&mut self) -> Result<usize, Error> {
        Ok(u32::from_le_bytes(self.le::<4>()?) as usize)
    }

    fn line(&mut self) -> Result<String, Error> {
        let rest = self.code.get(self.at..).unwrap_or_default();
        let Some(n) = rest.iter().take(4096).position(|&b| b == b'\n') else { return format("a name is not ended") };
        let s = self.take(n + 1)?;
        Ok(String::from_utf8_lossy(s.get(..n).unwrap_or_default()).into_owned())
    }

    /// A string, refused when it is not UTF-8 (Python keeps lone surrogates): replacing its bytes could make two names
    /// one.
    fn text(&mut self, n: usize) -> Result<String, Error> {
        let s = self.take(n)?;
        String::from_utf8(s.to_vec()).map_err(|_| Error::Format("a string is not UTF-8 text".into()))
    }

    fn push(&mut self, v: Value) -> Result<(), Error> {
        if self.stack.len() >= MAX_STACK {
            return format("the description is too deep");
        }
        self.stack.push(v);
        Ok(())
    }

    fn pop(&mut self) -> Result<Value, Error> {
        self.stack.pop().ok_or_else(|| Error::Format("the description takes from an empty stack".into()))
    }

    fn top(&mut self) -> Result<&mut Value, Error> {
        self.stack.last_mut().ok_or_else(|| Error::Format("the description uses an empty stack".into()))
    }

    /// Where the topmost mark is on the stack.
    fn mark(&self) -> Result<usize, Error> {
        self.stack.iter().rposition(|v| *v == Value::Mark).ok_or_else(|| Error::Format("a mark is missing".into()))
    }

    /// Everything above the topmost mark, which is removed.
    fn pop_mark(&mut self) -> Result<Vec<Value>, Error> {
        let items = self.stack.split_off(self.mark()? + 1);
        self.stack.pop();
        Ok(items)
    }

    fn count(&mut self, n: usize) -> Result<(), Error> {
        self.items = self.items.saturating_add(n);
        if self.items > MAX_ITEMS { format("the description holds too many items") } else { Ok(()) }
    }

    fn memo_put(&mut self, key: u32) -> Result<(), Error> {
        if self.memo.len() >= MAX_MEMO {
            return format("the description remembers too much");
        }
        let v = self.copy_top()?;
        self.memo.insert(key, v);
        Ok(())
    }

    fn memo_get(&mut self, key: u32) -> Result<(), Error> {
        let missing = || Error::Format(format!("the description uses memo {key}, never set"));
        let c = self.memo.get(&key).map(cost).ok_or_else(missing)?;
        self.charge(c)?;
        let v = self.memo.get(&key).cloned().ok_or_else(missing)?;
        self.push(v)
    }

    fn set_items(&mut self, items: Vec<Value>) -> Result<(), Error> {
        if !items.len().is_multiple_of(2) {
            return format("a dictionary has a key without a value");
        }
        self.count(items.len())?;
        // Python would set numbers of the tensor here, so the ones stored are not the tensor's
        if matches!(self.top()?, Value::TensorRef { .. } | Value::Storage { .. }) {
            return format("a tensor or its storage has items set, which this reader does not apply");
        }
        if let Value::Dict(d) = *self.top()? {
            let (Some(dict), Some(keys)) = (self.dicts.get_mut(d), self.keys.get_mut(d)) else { return format("a dictionary is missing") };
            let mut it = items.into_iter();
            while let (Some(k), Some(v)) = (it.next(), it.next()) {
                retain(&mut self.retained, held(&v))?;
                // a key set again replaces its value, as Python's SETITEM does
                let name = if let Value::Str(name) = &k { Some(name) } else { None };
                if let Some(slot) = name.and_then(|n| keys.get(n)).and_then(|&i| dict.get_mut(i)) {
                    slot.1 = v;
                    continue;
                }
                let slots = if dict.is_empty() { 1 + FIRST } else { 1 };
                // a text key is kept twice: with its value, and in the index
                retain(&mut self.retained, slots * DICT_ITEM + held(&k) + name.map_or(0, String::len))?;
                if let Some(name) = name {
                    keys.insert(name.clone(), dict.len());
                }
                dict.push((k, v));
            }
        }
        // items set on an object we do not know are dropped
        Ok(())
    }

    fn append(&mut self, items: Vec<Value>) -> Result<(), Error> {
        self.count(items.len())?;
        if let Value::List(l) = *self.top()? {
            let list = self.lists.get_mut(l).ok_or_else(|| Error::Format("a list is missing".into()))?;
            let slots = items.len().saturating_add(if list.is_empty() { FIRST } else { 0 });
            let holds = items.iter().map(held).fold(0, usize::saturating_add);
            retain(&mut self.retained, slots.saturating_mul(LIST_ITEM).saturating_add(holds))?;
            list.extend(items);
        }
        Ok(())
    }

    fn reduce(&mut self, callable: Value, args: Value) -> Result<Value, Error> {
        let Value::Global(module, name) = callable else { return Ok(Value::Opaque) };
        // a call that makes a tensor is applied or refused, never dropped as if it were metadata: a weight left out
        // while the others load would make a model that runs and gives wrong results
        let rebuild = (module == "torch" || module.starts_with("torch.")) && name.starts_with("_rebuild");
        let args = match args {
            Value::Tuple(a, _) => a,
            _ if rebuild => return format(format!("`{module}.{name}` is called without its arguments")),
            _ => return Ok(Value::Opaque),
        };
        Ok(match (module.as_str(), name.as_str()) {
            ("collections", "OrderedDict") if args.is_empty() => self.new_dict()?,
            ("torch._utils", "_rebuild_tensor_v2") | ("torch._utils", "_rebuild_tensor") => self.tensor(args)?,
            ("torch._utils", "_rebuild_parameter") => match args.into_iter().next() {
                Some(t @ Value::TensorRef { .. }) => t,
                _ => return format("a parameter is not made from a tensor"),
            },
            // the state a parameter may carry (`keep_vars`) is Python attributes, set on it after it is made
            ("torch._utils", "_rebuild_parameter_with_state") => {
                if !self.harmless_state(args.get(3)) {
                    return format("a parameter's saved state replaces its numbers, which this reader does not apply");
                }
                match args.into_iter().next() {
                    Some(t @ Value::TensorRef { .. }) => t,
                    _ => return format("a parameter is not made from a tensor"),
                }
            }
            // such as `torch._tensor._rebuild_from_type_v2` (a tensor with Python attributes) or a quantized tensor
            _ if rebuild => return format(format!("a tensor is made by `{module}.{name}`, which this reader does not apply")),
            _ => Value::Opaque,
        })
    }

    /// Whether a parameter's saved state (none, a dictionary of attributes, or that and a dictionary of slots) leaves its
    /// numbers alone: an attribute called `data` would replace them. A dictionary is checked through its key index, so
    /// a pickle that hands the same large dictionary over and over costs one look-up each time, not a scan.
    fn harmless_state(&self, state: Option<&Value>) -> bool {
        let plain = |v: &Value| match v {
            Value::None => true,
            Value::Dict(d) => self.keys.get(*d).is_some_and(|k| !k.contains_key("data")),
            _ => false,
        };
        match state {
            None => true,
            Some(Value::Tuple(t, _)) => t.len() == 2 && t.iter().all(plain),
            Some(v) => plain(v),
        }
    }

    /// `_rebuild_tensor_v2(storage, offset, size, stride, requires_grad, hooks, metadata?)`, or the older
    /// `_rebuild_tensor(storage, offset, size, stride)`.
    fn tensor(&self, args: Vec<Value>) -> Result<Value, Error> {
        let mut a = args.into_iter();
        let (storage, offset, size, stride) = (a.next(), a.next(), a.next(), a.next());
        // a non-empty seventh argument holds flags such as `neg` or `conj`: the stored numbers are then not the tensor's
        match a.nth(2) {
            None | Some(Value::None) => {}
            Some(Value::Dict(d)) if self.dicts.get(d).is_some_and(Vec::is_empty) => {}
            Some(_) => return format("a tensor carries flags (such as negation) this reader does not apply"),
        }
        let dims = |t: Vec<Value>| -> Option<Vec<usize>> {
            if t.len() > MAX_DIMS {
                return None;
            }
            t.into_iter().map(|v| if let Value::Int(n) = v { usize::try_from(n).ok() } else { None }).collect()
        };
        let (Some(s @ Value::Storage { .. }), Some(Value::Int(o)), Some(Value::Tuple(size, _)), Some(Value::Tuple(stride, _))) =
            (storage, offset, size, stride)
        else {
            return format("a tensor is not made from a storage, an offset, a size and a stride");
        };
        match (usize::try_from(o).ok(), dims(size), dims(stride)) {
            (Some(offset), Some(size), Some(stride)) if size.len() == stride.len() => {
                Ok(Value::TensorRef { storage: Box::new(s), offset, size, stride })
            }
            _ => format("a tensor's offset, size or stride is not a list of whole numbers"),
        }
    }

    fn new_dict(&mut self) -> Result<Value, Error> {
        self.count(1)?;
        retain(&mut self.retained, DICT)?;
        self.dicts.push(Vec::new());
        self.keys.push(HashMap::new());
        Ok(Value::Dict(self.dicts.len() - 1))
    }

    /// The storage a persistent id names. Python makes a storage once, as it is first declared, and gives that one for
    /// every later id with its key, so a key declared as two things is refused: its tensors would be misread.
    fn persistent(&mut self, pid: Value) -> Result<Value, Error> {
        let Value::Tuple(t, _) = pid else { return Ok(Value::Opaque) };
        Ok(match t.as_slice() {
            [Value::Str(kind), Value::Global(module, class), Value::Str(key), _location, Value::Int(numel)] if kind == "storage" => {
                match usize::try_from(*numel) {
                    Ok(numel) => {
                        if let Some((m, c, n)) = self.storages.get(key) {
                            if (m, c, *n) != (module, class, numel) {
                                return format("a storage is declared twice, with two types or lengths");
                            }
                        } else {
                            let slots = if self.storages.is_empty() { 1 + FIRST } else { 1 };
                            retain(&mut self.retained, slots * STORAGE + key.len() + module.len() + class.len())?;
                            self.storages.insert(key.clone(), (module.clone(), class.clone(), numel));
                        }
                        Value::Storage { key: key.clone(), numel, float: module == "torch" && class == "FloatStorage" }
                    }
                    Err(_) => Value::Opaque,
                }
            }
            _ => Value::Opaque,
        })
    }

    /// Run to `STOP` and give the value it leaves.
    fn run(&mut self) -> Result<Value, Error> {
        for _ in 0..MAX_STEPS {
            let op = self.u8()?;
            match op {
                0x80 => {
                    let proto = self.u8()?;
                    if proto > 5 {
                        return format(format!("pickle protocol {proto} is not supported"));
                    }
                }
                0x95 => {
                    self.le::<8>()?; // FRAME: a length hint only
                }
                b'.' => return self.pop(),
                b'(' => self.push(Value::Mark)?,
                b'}' => {
                    let d = self.new_dict()?;
                    self.push(d)?
                }
                b']' => {
                    self.count(1)?;
                    retain(&mut self.retained, LIST)?;
                    self.lists.push(Vec::new());
                    self.push(Value::List(self.lists.len() - 1))?
                }
                b')' => self.push(Value::Tuple(Vec::new(), 1))?,
                b'N' => self.push(Value::None)?,
                0x88 => self.push(Value::Bool(true))?,
                0x89 => self.push(Value::Bool(false))?,
                b'K' => {
                    let v = self.u8()?;
                    self.push(Value::Int(i64::from(v)))?
                }
                b'M' => {
                    let v = u16::from_le_bytes(self.le::<2>()?);
                    self.push(Value::Int(i64::from(v)))?
                }
                b'J' => {
                    let v = i32::from_le_bytes(self.le::<4>()?);
                    self.push(Value::Int(i64::from(v)))?
                }
                0x8a => {
                    let n = usize::from(self.u8()?);
                    let bytes = self.take(n)?;
                    if n > 8 {
                        self.push(Value::Opaque)?;
                    } else {
                        let mut v: i64 = 0;
                        for (i, &b) in bytes.iter().enumerate() {
                            v |= i64::from(b) << (8 * i);
                        }
                        if n > 0 && n < 8 && bytes.last().is_some_and(|&b| b & 0x80 != 0) {
                            v -= 1i64 << (8 * n);
                        }
                        self.push(Value::Int(v))?
                    }
                }
                b'G' => {
                    let v = f64::from_be_bytes(self.le::<8>()?);
                    self.push(Value::Float(v))?
                }
                b'X' | b'T' => {
                    let n = self.len32()?;
                    let s = self.text(n)?;
                    self.push(Value::Str(s))?
                }
                0x8c | b'U' => {
                    let n = usize::from(self.u8()?);
                    let s = self.text(n)?;
                    self.push(Value::Str(s))?
                }
                b'B' => {
                    let n = self.len32()?;
                    self.take(n)?;
                    self.push(Value::Bytes)?
                }
                b'C' => {
                    let n = usize::from(self.u8()?);
                    self.take(n)?;
                    self.push(Value::Bytes)?
                }
                b't' => {
                    let from = self.mark()? + 1;
                    self.count(self.stack.len() - from)?;
                    let t = self.tuple(from)?;
                    self.pop()?; // the mark
                    self.push(t)?
                }
                0x85..=0x87 => {
                    let n = usize::from(op - 0x84);
                    let Some(from) = self.stack.len().checked_sub(n) else { return format("a tuple takes more than the stack has") };
                    if self.stack.iter().skip(from).any(|v| *v == Value::Mark) {
                        return format("a tuple takes a mark");
                    }
                    let t = self.tuple(from)?;
                    self.push(t)?
                }
                b'c' => {
                    let (module, name) = (self.line()?, self.line()?);
                    self.push(Value::Global(module, name))?
                }
                0x93 => {
                    let name = self.pop()?;
                    let module = self.pop()?;
                    match (module, name) {
                        (Value::Str(m), Value::Str(n)) => self.push(Value::Global(m, n))?,
                        _ => return format("a name is not two strings"),
                    }
                }
                b'R' => {
                    let args = self.pop()?;
                    let callable = self.pop()?;
                    let v = self.reduce(callable, args)?;
                    self.push(v)?
                }
                0x81 => {
                    self.pop()?;
                    self.pop()?;
                    self.push(Value::Opaque)?
                }
                b'b' => {
                    // the state of an object we do not build, dropped. A tensor's is refused: `torch.save` never
                    // writes one, and `Tensor.__setstate__` reads it by position, where a four-item state is a new
                    // storage and the first of a five-item one (a dictionary keyed 0 to 4 included) new numbers. So is a
                    // storage's: Python sets its attributes, the numbers and their type among them
                    self.pop()?;
                    if matches!(self.top()?, Value::TensorRef { .. } | Value::Storage { .. }) {
                        return format("a tensor or its storage is given a saved state, which this reader does not apply");
                    }
                }
                b'Q' => {
                    let pid = self.pop()?;
                    let storage = self.persistent(pid)?;
                    self.push(storage)?
                }
                b's' => {
                    let v = self.pop()?;
                    let k = self.pop()?;
                    self.set_items(vec![k, v])?
                }
                b'u' => {
                    let items = self.pop_mark()?;
                    self.set_items(items)?
                }
                b'a' => {
                    let v = self.pop()?;
                    self.append(vec![v])?
                }
                b'e' => {
                    let items = self.pop_mark()?;
                    self.append(items)?
                }
                b'q' => {
                    let k = self.u8()?;
                    self.memo_put(u32::from(k))?
                }
                b'r' => {
                    let k = u32::from_le_bytes(self.le::<4>()?);
                    self.memo_put(k)?
                }
                0x94 => {
                    let k = u32::try_from(self.memo.len()).map_err(|_| Error::Format("too many memo entries".into()))?;
                    self.memo_put(k)?
                }
                b'h' => {
                    let k = self.u8()?;
                    self.memo_get(u32::from(k))?
                }
                b'j' => {
                    let k = u32::from_le_bytes(self.le::<4>()?);
                    self.memo_get(k)?
                }
                b'0' => {
                    self.pop()?;
                }
                b'1' => {
                    self.pop_mark()?;
                }
                b'2' => {
                    let v = self.copy_top()?;
                    self.push(v)?
                }
                other => return format(format!("pickle opcode 0x{other:02x} is not supported")),
            }
        }
        format("the description does not end")
    }

    fn dict(&self, v: &Value) -> Option<&[(Value, Value)]> {
        if let Value::Dict(d) = v { self.dicts.get(*d).map(Vec::as_slice) } else { None }
    }
}

/// Where a tensor's numbers are: storage key, first element and count.
struct Wanted {
    name: String,
    key: String,
    offset: usize,
    shape: Vec<usize>,
    numel: usize,
}

/// The tensors described by the pickle `code`: the dictionary under `"state_dict"` when there is one, else the top
/// dictionary itself. Only contiguous float32 tensors are accepted.
fn describe(code: &[u8]) -> Result<Vec<Wanted>, Error> {
    let mut m = Machine::new(code);
    let top = m.run()?;
    let Some(entries) = m.dict(&top) else { return format("the checkpoint is not a dictionary") };
    let inner = entries.iter().find(|(k, _)| *k == Value::Str("state_dict".into())).map(|(_, v)| v);
    let entries = match inner {
        Some(v @ Value::Dict(_)) => m.dict(v).ok_or_else(|| Error::Format("its state_dict is not a dictionary".into()))?,
        // a tensor of a bare state dict may be called `state_dict`
        Some(Value::TensorRef { .. }) | None => entries,
        Some(_) => return format("its state_dict is not a dictionary"),
    };
    let mut out = Vec::new();
    for (k, v) in entries {
        let (Value::Str(name), Value::TensorRef { storage, offset, size, stride }) = (k, v) else { continue };
        let Value::Storage { key, numel: storage_len, float } = storage.as_ref() else { continue };
        if !float {
            return format(format!("`{name}` is not stored as 32-bit floats"));
        }
        let numel = size.iter().try_fold(1usize, |n, &d| n.checked_mul(d)).ok_or_else(|| Error::Format(format!("`{name}` is too large")))?;
        // contiguous, row-major: each stride is the product of the sizes after it (dimensions of size 1 may have any)
        // (a tensor with no elements is contiguous whatever its strides)
        let mut want = 1usize;
        for (&d, &s) in size.iter().zip(stride).rev().filter(|_| numel > 0) {
            if d != 1 && s != want {
                return format(format!("`{name}` is not stored contiguously"));
            }
            want = want.saturating_mul(d);
        }
        // (a tensor with no elements reads nothing, wherever its offset is)
        if numel > 0 && offset.checked_add(numel).is_none_or(|end| end > *storage_len) {
            return format(format!("`{name}` reaches past its storage"));
        }
        if !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') || key.is_empty() || key.len() > 64 {
            return format("a storage has a name that is not a plain key");
        }
        out.push(Wanted { name: name.clone(), key: key.clone(), offset: *offset, shape: size.clone(), numel });
    }
    Ok(out)
}

/// The float32 tensors of the checkpoint at `path`. See [`read_state_dict_from`].
pub fn read_state_dict(path: &Path) -> Result<StateDict, Error> {
    let f = std::fs::File::open(path).map_err(|e| Error::Archive(e.to_string()))?;
    read_state_dict_from(std::io::BufReader::new(f))
}

/// The float32 tensors of the checkpoint in `reader`. The archive is indexed once; its one `<root>/data.pkl` names the
/// root, and the byte order and the storages are read from exactly that root.
pub fn read_state_dict_from<R: Read + Seek>(reader: R) -> Result<StateDict, Error> {
    let arc = |e: craft_zip::Error| Error::Archive(e.to_string());
    // the pickle, the byte-order record and the storages are all read from one budget
    let limits = SeekableLimits { max_entries: MAX_FILES, max_metadata_bytes: MAX_DIRECTORY, max_total_bytes: MAX_PICKLE + 16 + MAX_STORAGE };
    let mut zip = SeekableArchive::open(reader, limits).map_err(arc)?;
    if zip.has_duplicate_names() {
        return format("the archive lists a file twice");
    }
    let roots: Vec<String> =
        zip.names().filter_map(|n| n.strip_suffix("data.pkl").map(str::to_owned)).filter(|root| root.is_empty() || root.ends_with('/')).collect();
    let root = match roots.as_slice() {
        [one] => one.clone(),
        [] => return format("the archive has no data.pkl"),
        _ => return format("the archive holds more than one checkpoint"),
    };
    let missing = |what: &str| Error::Format(format!("the archive has no {what}"));
    let code = zip.read(&format!("{root}data.pkl"), MAX_PICKLE).map_err(arc)?.ok_or_else(|| missing("data.pkl"))?;
    // a checkpoint says how its numbers are ordered; one without a `byteorder` record is little-endian
    if let Some(b) = zip.read(&format!("{root}byteorder"), 16).map_err(arc)?
        && b.trim_ascii() != b"little"
    {
        return format("the checkpoint's numbers are not little-endian");
    }
    let wanted = describe(&code)?;
    if wanted.is_empty() {
        return format("the checkpoint holds no tensors");
    }
    // the numbers made, names that share a storage included, stay within the same bound as the storages read
    let decoded = wanted.iter().try_fold(0usize, |sum, w| sum.checked_add(w.numel.checked_mul(4)?));
    if decoded.is_none_or(|n| n as u64 > MAX_STORAGE) {
        return format("the checkpoint's tensors are larger than allowed");
    }
    // a tensor with no elements reads nothing: its storage may be larger than allowed, and is not needed
    let mut keys: Vec<String> = wanted.iter().filter(|w| w.numel > 0).map(|w| w.key.clone()).collect();
    keys.sort_unstable();
    keys.dedup();
    let mut files: HashMap<String, Vec<u8>> = HashMap::new();
    let mut read = 0u64;
    for k in keys {
        let bytes = zip.read(&format!("{root}data/{k}"), MAX_STORAGE - read).map_err(arc)?.ok_or_else(|| missing(&format!("storage `{k}`")))?;
        read += bytes.len() as u64;
        files.insert(k, bytes);
    }
    let mut out = StateDict::new();
    for w in wanted {
        if w.numel == 0 {
            out.insert(w.name, Tensor { shape: w.shape, data: Vec::new() });
            continue;
        }
        let bytes = files.get(&w.key).ok_or_else(|| Error::Format("a storage is missing".into()))?;
        let span = w.offset.checked_mul(4).zip(w.numel.checked_mul(4)).and_then(|(a, n)| bytes.get(a..a.checked_add(n)?));
        let Some(span) = span else { return format(format!("`{}`'s storage is shorter than it says", w.name)) };
        let data: Vec<f32> = span.as_chunks::<4>().0.iter().map(|c| f32::from_le_bytes(*c)).collect();
        out.insert(w.name, Tensor { shape: w.shape, data });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(p: &mut Vec<u8>, t: &[u8]) {
        p.push(b'X');
        p.extend_from_slice(&(t.len() as u32).to_le_bytes());
        p.extend_from_slice(t);
    }

    fn int(p: &mut Vec<u8>, v: usize) {
        p.push(b'J');
        p.extend_from_slice(&(v as i32).to_le_bytes());
    }

    fn contiguous(shape: &[usize]) -> Vec<usize> {
        let mut stride = vec![1usize; shape.len()];
        for i in (0..shape.len().saturating_sub(1)).rev() {
            stride[i] = stride[i + 1] * shape[i + 1];
        }
        stride
    }

    /// `_rebuild_tensor_v2((storage, FloatStorage, key, cpu, numel), offset, shape, stride, False, OrderedDict()[, {flag:
    /// True}])`; `None` for the offset writes `None` there.
    fn rebuild(p: &mut Vec<u8>, key: &str, offset: Option<usize>, shape: &[usize], stride: &[usize], flag: Option<&str>) {
        p.extend_from_slice(b"ctorch._utils\n_rebuild_tensor_v2\n((");
        s(p, b"storage");
        p.extend_from_slice(b"ctorch\nFloatStorage\n");
        s(p, key.as_bytes());
        s(p, b"cpu");
        int(p, offset.unwrap_or(0) + shape.iter().product::<usize>());
        p.extend_from_slice(b"tQ");
        match offset {
            Some(o) => int(p, o),
            None => p.push(b'N'),
        }
        p.push(b'(');
        for &d in shape {
            int(p, d);
        }
        p.extend_from_slice(b"t(");
        for &d in stride {
            int(p, d);
        }
        p.push(b't');
        p.push(0x89);
        p.extend_from_slice(b"ccollections\nOrderedDict\n)R");
        if let Some(flag) = flag {
            p.extend_from_slice(b"}(");
            s(p, flag.as_bytes());
            p.extend_from_slice(&[0x88, b'u']);
        }
        p.extend_from_slice(b"tr");
        p.extend_from_slice(&7u32.to_le_bytes());
        p.push(b'R');
    }

    /// A pickle (protocol 2) of `{"state_dict": OrderedDict(name: tensor)}` in the shape `torch.save` writes, for float
    /// tensors stored in `data/<key>`.
    fn pickle(tensors: &[(&str, &str, usize, &[usize])]) -> Vec<u8> {
        let mut p = vec![0x80, 2, b'}', b'q', 0];
        p.push(b'(');
        s(&mut p, b"epoch");
        int(&mut p, 3);
        s(&mut p, b"state_dict");
        p.extend_from_slice(b"ccollections\nOrderedDict\n)R");
        p.push(b'(');
        for (name, key, offset, shape) in tensors {
            s(&mut p, name.as_bytes());
            rebuild(&mut p, key, Some(*offset), shape, &contiguous(shape), None);
        }
        p.extend_from_slice(b"uu.");
        p
    }

    /// A bare state dict (no wrapper) of `(name, the pickle that makes its value)`, set in that order.
    fn bare(entries: &[(&[u8], Vec<u8>)]) -> Vec<u8> {
        let mut p = vec![0x80, 2, b'}', b'('];
        for (name, value) in entries {
            s(&mut p, name);
            p.extend_from_slice(value);
        }
        p.extend_from_slice(b"u.");
        p
    }

    fn tensor(key: &str, offset: Option<usize>, shape: &[usize], stride: &[usize], flag: Option<&str>) -> Vec<u8> {
        let mut p = Vec::new();
        rebuild(&mut p, key, offset, shape, stride, flag);
        p
    }

    /// A zip of stored (uncompressed) files, as `torch.save` writes it.
    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let crc = |b: &[u8]| {
            let mut c = !0u32;
            for &x in b {
                c ^= u32::from(x);
                for _ in 0..8 {
                    c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
                }
            }
            !c
        };
        let (mut out, mut dir) = (Vec::new(), Vec::new());
        for (name, data) in files {
            let offset = out.len() as u32;
            let (c, n, len) = (crc(data), name.len() as u16, data.len() as u32);
            out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
            out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            for v in [c, len, len] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&n.to_le_bytes());
            out.extend_from_slice(&[0, 0]);
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            dir.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            for v in [c, len, len] {
                dir.extend_from_slice(&v.to_le_bytes());
            }
            dir.extend_from_slice(&n.to_le_bytes());
            dir.extend_from_slice(&[0; 12]);
            dir.extend_from_slice(&offset.to_le_bytes());
            dir.extend_from_slice(name.as_bytes());
        }
        let cd = out.len() as u32;
        out.extend_from_slice(&dir);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(dir.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out
    }

    fn floats(v: &[f32]) -> Vec<u8> {
        v.iter().flat_map(|f| f.to_le_bytes()).collect()
    }

    #[test]
    fn a_checkpoint_gives_its_tensors_with_their_shapes() {
        let pkl = pickle(&[("model.head.weight", "0", 0, &[2, 3]), ("model.tail.weight", "1", 2, &[2])]);
        let archive = zip(&[
            ("ck/data.pkl", &pkl),
            ("ck/byteorder", b"little"),
            ("ck/data/0", &floats(&[1., 2., 3., 4., 5., 6.])),
            ("ck/data/1", &floats(&[0., 0., 7., 8.])),
        ]);
        let sd = read_state_dict_from(std::io::Cursor::new(archive)).unwrap();
        assert_eq!(sd["model.head.weight"], Tensor { shape: vec![2, 3], data: vec![1., 2., 3., 4., 5., 6.] });
        assert_eq!(sd["model.tail.weight"].data, vec![7., 8.], "the offset into the storage is honoured");
        // a storage listed twice could be read as either copy: the archive is refused, not guessed at
        let twice =
            zip(&[("ck/data.pkl", &pkl), ("ck/data/0", &floats(&[1.; 6])), ("ck/data/0", &floats(&[2.; 6])), ("ck/data/1", &floats(&[0.; 4]))]);
        assert!(matches!(read_state_dict_from(std::io::Cursor::new(twice)), Err(Error::Format(m)) if m.contains("twice")));
        // a tensor with no elements reads nothing, even with its offset past the end of an empty storage
        let mut empty = tensor("0", Some(5), &[0], &[1], None);
        let at = empty.windows(5).position(|w| w == [b'J', 5, 0, 0, 0]).unwrap();
        empty[at + 1] = 0; // the storage holds no numbers
        let pkl = bare(&[(b"e", empty), (b"w", tensor("1", Some(0), &[2], &[1], None))]);
        let archive = zip(&[("ck/data.pkl", &pkl), ("ck/data/0", b""), ("ck/data/1", &floats(&[3., 4.]))]);
        let sd = read_state_dict_from(std::io::Cursor::new(archive)).unwrap();
        assert_eq!(sd["e"], Tensor { shape: vec![0], data: vec![] });
        assert_eq!(sd["w"].data, vec![3., 4.]);
        // ... so its storage is not looked for, unless a tensor with elements shares it
        let archive = zip(&[("ck/data.pkl", &pkl), ("ck/data/1", &floats(&[3., 4.]))]);
        assert_eq!(read_state_dict_from(std::io::Cursor::new(archive)).unwrap(), sd);
        let shared = bare(&[(b"e", tensor("0", Some(2), &[0], &[1], None)), (b"w", tensor("0", Some(0), &[2], &[1], None))]);
        let archive = zip(&[("ck/data.pkl", &shared), ("ck/data/0", &floats(&[3., 4.]))]);
        assert_eq!(read_state_dict_from(std::io::Cursor::new(archive)).unwrap(), sd);
        let archive = zip(&[("ck/data.pkl", &shared)]);
        assert!(matches!(read_state_dict_from(std::io::Cursor::new(archive)), Err(Error::Format(m)) if m.contains("no storage `0`")));
    }

    /// What `torch.save` and Python allow that a careless reader gets wrong: each loads as Python would load it, or is
    /// refused, never read as something else.
    #[test]
    fn state_dicts_load_as_python_would_or_are_refused() {
        let names = |code: &[u8]| describe(code).map(|w| w.into_iter().map(|w| (w.name, w.shape)).collect::<Vec<_>>());
        // a key set twice keeps its last value
        let twice = bare(&[(b"w", tensor("0", Some(0), &[4], &[1], None)), (b"w", tensor("1", Some(0), &[2], &[1], None))]);
        assert_eq!(names(&twice).unwrap(), vec![("w".to_string(), vec![2])]);
        // a tensor of a bare state dict may be called `state_dict`
        let called = bare(&[(b"state_dict", tensor("0", Some(0), &[3], &[1], None))]);
        assert_eq!(names(&called).unwrap(), vec![("state_dict".to_string(), vec![3])]);
        // a tensor with no elements is contiguous whatever its strides
        let empty = bare(&[(b"w", tensor("0", Some(0), &[2, 0, 3], &[3, 3, 1], None))]);
        assert_eq!(names(&empty).unwrap(), vec![("w".to_string(), vec![2, 0, 3])]);
        // a parameter saved with its state (`keep_vars`) gives its tensor
        let mut with_state = b"ctorch._utils\n_rebuild_parameter_with_state\n(".to_vec();
        with_state.extend(tensor("0", Some(0), &[2], &[1], None));
        with_state.extend_from_slice(b"\x89ccollections\nOrderedDict\n)R}tR");
        assert_eq!(names(&bare(&[(b"w", with_state)])).unwrap(), vec![("w".to_string(), vec![2])]);
        // ... unless that state sets `data`, which would replace the numbers read
        let mut replaced = b"ctorch._utils\n_rebuild_parameter_with_state\n(".to_vec();
        replaced.extend(tensor("0", Some(0), &[2], &[1], None));
        replaced.extend_from_slice(b"\x89ccollections\nOrderedDict\n)R}(");
        s(&mut replaced, b"data");
        replaced.extend(tensor("1", Some(0), &[2], &[1], None));
        replaced.extend_from_slice(b"utR");
        assert!(matches!(describe(&bare(&[(b"w", replaced)])), Err(Error::Format(m)) if m.contains("saved state")));
        // a tensor given a state (BUILD) is refused, whatever the state: Python reads it by position, so even a
        // dictionary keyed 0 to 4 gives new numbers
        let built = |state: &[u8]| [tensor("0", Some(0), &[2], &[1], None), state.to_vec(), b"b".to_vec()].concat();
        let legacy = built(b"(J\x00\x00\x00\x00J\x00\x00\x00\x00J\x02\x00\x00\x00J\x01\x00\x00\x00t");
        let mut keyed = b"}(".to_vec();
        for i in 0u8..5 {
            keyed.extend_from_slice(&[b'K', i]);
            keyed.extend(if i == 0 { tensor("1", Some(0), &[2], &[1], None) } else { vec![b'N'] });
        }
        keyed.push(b'u');
        // so is its storage, whose state sets its attributes (the numbers and their type) before the tensor is made
        let w = tensor("0", Some(0), &[2], &[1], None);
        let at = w.iter().position(|&b| b == b'Q').unwrap() + 1;
        let on_storage = [&w[..at], b"}b", &w[at..]].concat();
        for state in [built(b"}"), legacy, built(&keyed), on_storage] {
            assert!(matches!(describe(&bare(&[(b"w", state)])), Err(Error::Format(m)) if m.contains("given a saved state")));
        }
        // refused, where a weight would otherwise be dropped or misread while the others load
        let negated = bare(&[(b"w", tensor("0", Some(0), &[2], &[1], Some("neg")))]);
        assert!(matches!(describe(&negated), Err(Error::Format(m)) if m.contains("flags")));
        let no_offset = bare(&[(b"v", tensor("0", Some(0), &[2], &[1], None)), (b"w", tensor("1", None, &[2], &[1], None))]);
        assert!(matches!(describe(&no_offset), Err(Error::Format(m)) if m.contains("storage, an offset")));
        let unargued = bare(&[(b"v", tensor("0", Some(0), &[2], &[1], None)), (b"w", b"ctorch._utils\n_rebuild_tensor_v2\nNR".to_vec())]);
        assert!(matches!(describe(&unargued), Err(Error::Format(m)) if m.contains("without its arguments")));
        let mut typed = b"ctorch._tensor\n_rebuild_from_type_v2\n(ctorch._utils\n_rebuild_tensor_v2\nctorch\nTensor\n".to_vec();
        typed.extend_from_slice(b")}tR"); // (function, type, its arguments, the attributes)
        let typed = bare(&[(b"v", tensor("0", Some(0), &[2], &[1], None)), (b"w", typed)]);
        assert!(matches!(describe(&typed), Err(Error::Format(m)) if m.contains("_rebuild_from_type_v2")));
        let surrogates =
            bare(&[(b"w\xed\xa0\x80", tensor("0", Some(0), &[2], &[1], None)), (b"w\xed\xa0\x81", tensor("1", Some(0), &[2], &[1], None))]);
        assert!(matches!(describe(&surrogates), Err(Error::Format(m)) if m.contains("UTF-8")), "two names are never made one");
    }

    #[test]
    fn a_storage_is_declared_as_one_thing() {
        let names = |code: &[u8]| describe(code).map(|w| w.into_iter().map(|w| (w.name, w.shape)).collect::<Vec<_>>());
        // a storage declared twice: as one thing, two tensors share it; as two, Python keeps the first, so reading each
        // tensor by its own would misread one of them, even when the first is outside the state dict
        let w = || tensor("0", Some(0), &[2], &[1], None);
        let nested = |outer: Vec<u8>| bare(&[(b"other", outer), (b"state_dict", [b"}(X\x01\x00\x00\x00w".to_vec(), w(), b"u".to_vec()].concat())]);
        assert_eq!(names(&nested(w())).unwrap(), vec![("w".to_string(), vec![2])]);
        let replaced = |from: &[u8], to: &[u8]| {
            let t = w();
            let at = t.windows(from.len()).position(|x| x == from).unwrap();
            [&t[..at], to, &t[at + from.len()..]].concat()
        };
        for outer in [replaced(b"FloatStorage", b"DoubleStorage"), tensor("0", Some(0), &[3], &[1], None)] {
            assert!(matches!(describe(&nested(outer)), Err(Error::Format(m)) if m.contains("declared twice")));
        }
    }

    /// A file whose bytes do not match its CRC-32 checksum is refused, and so is one saved without checksums
    /// (`torch.serialization.set_crc32_options(False)` writes zeros): the numbers are never read unchecked.
    #[test]
    fn storages_that_do_not_match_their_checksums_are_refused() {
        let pkl = pickle(&[("w", "0", 0, &[2, 3])]);
        let numbers = floats(&[1., 2., 3., 4., 5., 6.]);
        let archive = zip(&[("ck/data.pkl", &pkl), ("ck/byteorder", b"little"), ("ck/data/0", &numbers)]);
        let read = |a: Vec<u8>| read_state_dict_from(std::io::Cursor::new(a));
        assert_eq!(read(archive.clone()).unwrap()["w"].data, vec![1., 2., 3., 4., 5., 6.], "the checksums written match");
        // one number changed after the checksum was taken
        let mut changed = archive.clone();
        let at = changed.windows(numbers.len()).position(|w| w == numbers).unwrap();
        changed[at + 5] ^= 0x40;
        assert!(matches!(read(changed), Err(Error::Archive(_))));
        // no checksums: the local and central headers of the storage hold zeros
        let mut unchecked = archive;
        let name = b"ck/data/0";
        let at: Vec<usize> = unchecked.windows(name.len()).enumerate().filter(|(_, w)| *w == name).map(|(i, _)| i).collect();
        for i in at {
            let crc = match () {
                _ if i >= 30 && unchecked[i - 30..i - 26] == 0x0403_4b50u32.to_le_bytes() => i - 30 + 14,
                _ if i >= 46 && unchecked[i - 46..i - 42] == 0x0201_4b50u32.to_le_bytes() => i - 46 + 16,
                _ => continue,
            };
            unchecked[crc..crc + 4].fill(0);
        }
        assert!(matches!(read(unchecked), Err(Error::Archive(_))));
    }

    /// Python sets items of a tensor, or of the storage it is made from, as it reads them: the numbers stored are then
    /// not the tensor's.
    #[test]
    fn items_set_on_a_tensor_or_its_storage_are_refused() {
        let w = tensor("0", Some(0), &[2], &[1], None);
        let at = w.iter().position(|&b| b == b'Q').unwrap() + 1;
        for set in [b"K\x00K\x05s".as_slice(), b"(K\x00K\x05u"] {
            let on_tensor = [&w, set].concat();
            let on_storage = [&w[..at], set, &w[at..]].concat();
            for changed in [on_tensor, on_storage] {
                assert!(matches!(describe(&bare(&[(b"w", changed)])), Err(Error::Format(m)) if m.contains("items set")));
            }
            // items set on an object this reader does not know are still left out
            let unknown = [b"cposixpath\nPath\n)R".as_slice(), set].concat();
            assert_eq!(describe(&bare(&[(b"other", unknown), (b"w", w.clone())])).map(|w| w.len()), Ok(1));
        }
    }

    /// The memory budgets are for hostile files: as many tensors as an archive can hold storages for fit in them.
    #[test]
    fn a_checkpoint_of_very_many_tensors_fits_the_budgets() {
        let names: Vec<String> = (0..MAX_FILES).map(|i| format!("model.layers.{i}.self_attention.projection.weight")).collect();
        let entries: Vec<_> =
            names.iter().enumerate().map(|(i, n)| (n.as_bytes(), tensor(&i.to_string(), Some(0), &[2, 3, 4, 5], &[60, 20, 5, 1], None))).collect();
        assert_eq!(describe(&bare(&entries)).map(|w| w.len()), Ok(names.len()));
    }

    #[test]
    fn hostile_pickles_are_errors_never_panics() {
        let good = pickle(&[("w", "0", 0, &[4])]);
        for n in 0..good.len() {
            let _ = describe(&good[..n]);
        }
        for at in 0..good.len() {
            for x in [0x01u8, 0x5a, 0xff] {
                let mut bad = good.clone();
                bad[at] ^= x;
                let _ = describe(&bad);
            }
        }
        // a tensor that reaches past its storage, a non-float storage, and a pickle that calls something else
        let mut past = good.clone();
        let at = past.windows(5).position(|w| w == [b'J', 4, 0, 0, 0]).unwrap();
        past[at + 1] = 3; // storage of 3 numbers for a tensor of 4
        assert!(describe(&past).is_err());
        let at = good.windows(12).position(|w| w == b"FloatStorage").unwrap();
        let half = [&good[..at], b"HalfStorage".as_slice(), &good[at + 12..]].concat();
        assert!(matches!(describe(&half), Err(Error::Format(m)) if m.contains("32-bit floats")), "half floats are refused, not misread");
        let call = b"\x80\x02cos\nsystem\nX\x02\x00\x00\x00lsR.";
        assert!(matches!(describe(call), Err(Error::Format(_))), "a call is never made, and is not a checkpoint");
        // endless and deep descriptions stop
        assert!(describe(&vec![b'('; 2 << 20]).is_err());
        // deeply nested tuples are refused, before they are deep enough to overflow a recursive drop
        let mut deep = vec![0x80, 2];
        deep.extend(std::iter::repeat_n(b'(', 100_000));
        deep.extend(std::iter::repeat_n(b't', 100_000));
        deep.push(b'.');
        assert!(describe(&deep).is_err());
        // a long string referenced over and over is a copy each time, and the copies are bounded
        let mut copies = vec![0x80, 2, b'X'];
        copies.extend_from_slice(&(1u32 << 20).to_le_bytes());
        copies.extend(std::iter::repeat_n(b'a', 1 << 20));
        copies.extend_from_slice(&[b'q', 0]);
        copies.extend(std::iter::repeat_n([b'h', 0], 400).flatten());
        copies.push(b'.');
        assert!(matches!(describe(&copies), Err(Error::Format(m)) if m.contains("copies")));
        // dictionaries and lists made and dropped are still kept, so the memory they take is bounded: many empty ones,
        // and fewer that hold one item each (which make room for several)
        let empty = (b"}0]0".as_slice(), 2_000_000);
        let dicts = (b"}K\x00K\x00s0".as_slice(), 500_000);
        let lists = (b"]K\x00a0".as_slice(), 800_000);
        for (each, times) in [empty, dicts, lists] {
            let made = [&[0x80, 2], each.repeat(times).as_slice(), b"}."].concat();
            assert!(matches!(describe(&made), Err(Error::Format(m)) if m.contains("too much memory")));
            let few = [&[0x80, 2], each.repeat(times / 100).as_slice(), b"}."].concat();
            assert_eq!(describe(&few).map(|w| w.len()), Ok(0), "fewer of them are read");
        }
        // tuples are charged as they are made, marked or of a fixed length, wherever they end up
        let marked = [b"(".to_vec(), b"N".repeat(1000), b"t0".to_vec()].concat();
        for (each, times) in [(marked.as_slice(), 5_000), (b"NNN\x870".as_slice(), 1_500_000)] {
            let made = [&[0x80, 2], each.repeat(times).as_slice(), b"}."].concat();
            assert!(matches!(describe(&made), Err(Error::Format(m)) if m.contains("too much memory")));
        }
        // what the items hold counts too: copies within their own budget, with a long literal, in a list, as values, and as
        // the values of one key set again and again
        let literal = |n: usize| [b"X".as_slice(), &(n as u32).to_le_bytes(), &vec![b'a'; n]].concat();
        let (long, copy) = ([literal(1 << 20), b"q\x000".to_vec()].concat(), b"h\x00".as_slice());
        let key = |i: u8| [b'K', i];
        let listed = [b"](".to_vec(), copy.repeat(240), literal(32 << 20), b"e0".to_vec()].concat();
        let valued =
            [b"}(".to_vec(), (0..240).flat_map(|i| [&key(i), copy].concat()).collect(), key(240).to_vec(), literal(32 << 20), b"u0".to_vec()]
                .concat();
        let again = [b"}(".to_vec(), [literal(1), copy.to_vec()].concat().repeat(240), literal(1), literal(32 << 20), b"u0".to_vec()].concat();
        for held in [listed, valued, again] {
            let code = [&[0x80, 2], long.as_slice(), &held, b"}."].concat();
            assert!(matches!(describe(&code), Err(Error::Format(m)) if m.contains("too much memory")));
        }
    }
}
