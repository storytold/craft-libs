#[path = "pattern_bindings.rs"]
mod pattern_bindings;
#[path = "pattern_schedule.rs"]
mod pattern_schedule;
use super::{EvaluationContext, ProgramCode, function_call::PatternTarget, operation, value_type, vector::PatternComponent};
use craft_material_document::{Value, ValueType};
use pattern_bindings::PatternBindings;
use pattern_schedule::PatternSchedule;
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

#[derive(Default)]
pub(crate) struct PatternShader {
    pub source: String,
    pub constants: Vec<[u32; 4]>,
    pub sampled_slots: BTreeSet<usize>,
    pub scope_fields: String,
    pub scope_bytes: usize,
    scopes: BTreeMap<String, usize>,
    bound_draw: bool,
    strings: BTreeMap<String, u32>,
    registers: usize,
    programs: usize,
    quadrant_base: Option<usize>,
    leaf: Option<(usize, String)>,
    leaf_functions: BTreeMap<String, String>,
}

fn lanes(kind: ValueType) -> usize {
    use ValueType::*;
    match kind {
        Float2 | Integer2 => 2,
        Float3 | Integer3 => 3,
        Float4 | Integer4 => 4,
        _ => 1,
    }
}

fn integer(kind: ValueType) -> bool {
    matches!(kind, ValueType::Integer | ValueType::Integer2 | ValueType::Integer3 | ValueType::Integer4)
}

fn shader_type(kind: ValueType) -> String {
    let scalar = if kind == ValueType::String {
        "u32"
    } else if kind == ValueType::Boolean {
        "bool"
    } else if integer(kind) {
        "i32"
    } else {
        "f32"
    };
    match lanes(kind) {
        1 => scalar.into(),
        n => format!("vec{n}<{scalar}>"),
    }
}

impl PatternShader {
    pub fn declare_scopes<'a>(
        &mut self,
        declarations: impl Iterator<Item = &'a BTreeMap<String, ValueType>>,
        depth: u32,
        bound_draw: bool,
    ) -> Option<()> {
        self.source.push_str(include_str!("uniform_math.wgsl"));
        self.source.push_str(include_str!("pattern_math.wgsl"));
        self.bound_draw = bound_draw;
        for names in declarations {
            for name in names.keys() {
                let slot = self.scopes.len();
                self.scopes.entry(name.clone()).or_insert(slot);
            }
        }
        let count = self.scopes.len();
        if count == 0 {
            self.source.push_str("fn resume_scopes() {}\n");
            return Some(());
        }

        // Each name has a head, then one link and one packed value per depth
        let stride = 1 + (usize::try_from(depth).ok()? + 1) * 2;
        let size = count.checked_mul(stride)?;
        self.scope_bytes = size.checked_mul(16)?;
        writeln!(self.scope_fields, "locals: array<vec4u, {size}>,").ok()?;
        writeln!(self.source, "const LOCAL_COUNT = {count}u;\nconst LOCAL_STRIDE = {stride}u;").ok()?;
        self.source.push_str(include_str!("pattern_scope.wgsl"));
        Some(())
    }

    pub fn binding(&self, name: &str, modes: bool) -> Option<String> {
        let slot = self.scopes.get(name)?;
        Some(format!("(scope_index({slot}u) {} 0u)", if modes { "==" } else { "!=" }))
    }

    /// A property that references only missing user values becomes dynamic inside their declaring scope.
    pub fn runtime_selector(&self, program: &ProgramCode, published: &BTreeMap<String, Value>) -> Option<String> {
        if !program.uses_fixed_image_slot(published) {
            return Some("true".into());
        }

        if program.output_is_literal() {
            return None;
        }

        let conditions = program
            .instructions
            .iter()
            .filter_map(|op| match &op.value {
                Some(Value::Text(name)) if !op.literal && op.definition.id.starts_with("get_") => self.binding(name, false),
                _ => None,
            })
            .collect::<Vec<_>>();
        (!conditions.is_empty()).then(|| conditions.join(" || "))
    }

    // A shadowing write or an untaken branch can leave an invalid published getter unevaluated
    fn missing_value(&self, name: &str, kind: ValueType) -> String {
        let missing = self.binding(name, true).unwrap_or_else(|| "true".into());
        pattern_bindings::unpack(kind, &format!("missing_value({missing})"))
    }

    fn scoped_value(&self, name: &str, kind: ValueType, modes: bool, seed: bool, fallback: String) -> String {
        let Some(slot) = self.scopes.get(name) else { return fallback };
        let ty = shader_type(kind);
        if modes {
            return format!("select({fallback}, {ty}(), scope_index({slot}u) != 0u)");
        }

        let value = pattern_bindings::unpack(kind, &format!("scope_read({slot}u, {}u, {seed})", kind as u32));
        format!("select({fallback}, {value}, scope_index({slot}u) != 0u)")
    }

    fn begin_property(&self, bindings: &PatternBindings, output: &mut String) -> Option<()> {
        for (name, (_, kind)) in &bindings.writes {
            let slot = self.scopes.get(name)?;
            let undefined = self.bound_draw && matches!(kind, ValueType::Float | ValueType::Float2 | ValueType::Float3);
            writeln!(output, "    scope_enter({slot}u, {}u, {undefined});", *kind as u32).ok()?;
        }
        Some(())
    }

    fn finish_property(&self, bindings: &PatternBindings, output: &mut String) -> Option<()> {
        for (name, (variable, _)) in &bindings.writes {
            let slot = self.scopes.get(name)?;
            writeln!(output, "    if {variable}.kind != 0u {{ scope_write({slot}u, {variable}.kind, {variable}.words); }}").ok()?;
        }
        Some(())
    }
}

impl PatternShader {
    // Relative loads let a compiled quadrant use different constants at each tree level
    pub fn begin_quadrant(&mut self) {
        self.quadrant_base = Some(self.constants.len());
        self.programs = 0;
        self.leaf_functions.clear();
    }

    fn program_prefix(&self) -> String {
        let namespace = if self.quadrant_base.is_some() { "quadrant_program" } else { "p" };
        format!("{namespace}{}", self.programs)
    }

    fn constant_index(&self, index: usize) -> String {
        if let Some((base, _)) = &self.leaf {
            return format!("call_base + {}u", index - base);
        }

        match self.quadrant_base {
            Some(base) => format!("quadrant_base + {}u", index - base),
            None => index.to_string(),
        }
    }

    pub fn constant(&mut self, value: &Value) -> Option<String> {
        let index = self.constant_index(self.constants.len());
        self.push_constant(value)?;
        Some(pattern_bindings::unpack(ValueType::of(value)?, &format!("constants[{index}]")))
    }

    fn push_constant(&mut self, value: &Value) -> Option<()> {
        let kind = ValueType::of(value)?;
        let canonical = value_type::canonical(value.clone()).ok()?;
        let value = &canonical;
        let words = if let Value::Text(value) = value {
            // String values only participate in assignment and equality
            let next = u32::try_from(self.strings.len()).ok()?.checked_add(1)?;
            let id = if value.is_empty() { 0 } else { *self.strings.entry(value.clone()).or_insert(next) };
            [id, 0, 0, 0]
        } else if let Value::Bool(value) = value {
            [u32::from(*value), 0, 0, 0]
        } else if integer(kind) {
            value_type::integers(value).ok()?.map(|v| v as u32)
        } else {
            value_type::floats(value).ok()?.map(f32::to_bits)
        };
        self.constants.push(words);
        Some(())
    }

    pub fn program(&mut self, program: &ProgramCode, frame: &EvaluationContext<'_>, modes: bool) -> Option<String> {
        self.emit_program(program, frame, modes, &mut PatternBindings::default(), 0)
    }

    #[allow(clippy::cognitive_complexity, reason = "one branch for each kind of instruction, moved as is from MaterialCraft")]
    fn emit_program(
        &mut self,
        program: &ProgramCode,
        frame: &EvaluationContext<'_>,
        modes: bool,
        bindings: &mut PatternBindings,
        depth: usize,
    ) -> Option<String> {
        self.registers = self.registers.checked_add(program.instructions.len())?;
        if self.registers > super::MAX_REPEATED_INSTRUCTIONS {
            return None;
        }

        let prefix = if self.leaf.is_some() {
            "pattern_helper".to_owned()
        } else {
            let name = self.program_prefix();
            self.programs += 1;
            name
        };
        let mut output = String::new();
        bindings.declare(program, &prefix, &mut output)?;
        let mut emitted = vec![false; program.instructions.len()];
        let mut pending = vec![program.output];
        let prefixes = emit_prefixes(program, &prefix, &mut pending, &mut output)?;

        // Emit each register once in first-use order to preserve random draws and assignments
        let straight = program.sequence_prefixes.is_empty() && !program.instructions.iter().any(|op| matches!(op.definition.id, "ifelse" | "while"));

        // A bounded GPU stack avoids inlining a shared subtree once per conditional path
        let scheduled = !straight && program.sequence_prefixes.is_empty() && !program.instructions.iter().any(|op| op.definition.id == "while");
        let mut schedule = scheduled.then(|| PatternSchedule::new(program.instructions.len()));
        let mut statements = BTreeMap::new();
        let mut loops = Vec::new();
        while let Some(index) = pending.pop() {
            if std::mem::replace(emitted.get_mut(index)?, true) {
                continue;
            }

            let op = program.instructions.get(index)?;
            let kind = ValueType::from_code(op.type_code)?;
            let ty = shader_type(kind);
            let dependencies = pending.len();
            let start = output.len();
            if straight {
                writeln!(output, "    var {prefix}_value{index}: {ty};\n    {{").ok()?;
            } else if !scheduled {
                writeln!(output, "var<private> {prefix}_done{index}: bool;\nvar<private> {prefix}_value{index}: {ty};").ok()?;
                writeln!(output, "fn {prefix}_r{index}() -> {ty} {{\n    if {prefix}_done{index} {{ return {prefix}_value{index}; }}").ok()?;
            }

            let reference = |index: usize| {
                if scheduled {
                    let t = program.instructions.get(index).and_then(|op| ValueType::from_code(op.type_code)).unwrap_or(kind);
                    pattern_bindings::unpack(t, &format!("values[{index}]"))
                } else if straight {
                    format!("{prefix}_value{index}")
                } else {
                    format!("{prefix}_r{index}()")
                }
            };
            let id = op.definition.id;
            let name = match &op.value {
                Some(Value::Text(name)) => name.as_str(),
                _ => "",
            };
            let mut literal = None;
            let mut call_base = None;
            let expression = if let Some(component) = program.pattern_components.get(&index) {
                match *component {
                    PatternComponent::Zero => "0.0".into(),
                    PatternComponent::Register(source) => {
                        pending.push(source);
                        reference(source)
                    }
                }
            } else if id == "set" && bindings.arguments.contains_key(name) {
                format!("{ty}()")
            } else if id == "sequence" {
                let &[first, last] = op.inputs.as_slice() else { return None };
                if program.sequence_prefixes.is_empty() {
                    pending.push(first);
                    writeln!(output, "    _ = {};", reference(first)).ok()?;
                } else {
                    writeln!(output, "    {prefix}_prefix{first}();").ok()?;
                }
                pending.push(last);
                reference(last)
            } else if id == "while" {
                let &[init, condition, body] = op.inputs.as_slice() else { return None };
                pending.extend([init, condition, body]);
                let maximum = op.value.as_ref().and_then(Value::as_i32).unwrap_or(super::DEFAULT_LOOP_LIMIT);
                let limit = if maximum < 0 { String::new() } else { format!(" || iteration >= {maximum}u") };
                loops.push(index);
                writeln!(
                    output,
                    "    _ = {};
    var last: {ty};
    for (var iteration = 0u; ; iteration += 1u) {{
        {prefix}_clear{index}();
        if {}{limit} || invalid {{ break; }}
        if loop_budget == 0u {{ invalid = true; break; }}
        loop_budget -= 1u;
        {prefix}_clear{index}();
        last = {};
    }}",
                    reference(init),
                    reference(condition),
                    reference(body)
                )
                .ok()?;
                "last".into()
            } else if id == "ifelse"
                && let Some(schedule) = &mut schedule
            {
                schedule.branch(&mut self.constants, program, index, &mut pending)?;
                continue;
            } else if id == "ifelse" {
                let &[condition, yes, no] = op.inputs.as_slice() else { return None };
                pending.extend([condition, yes, no]);
                let mut arms = Vec::new();
                for (take_true, selected) in [(true, yes), (false, no)] {
                    let inputs = program.pattern_branches.get(&index).map_or(&[][..], |branches| branches.skipped(take_true));
                    pending.extend_from_slice(inputs);
                    let mut arm = String::new();
                    if take_true {
                        writeln!(arm, "let selected = {};", reference(selected)).ok()?;
                    }
                    for &input in inputs {
                        writeln!(arm, "_ = {};", reference(input)).ok()?;
                    }
                    let selected = if take_true { "selected".into() } else { reference(selected) };
                    writeln!(arm, "branch = {selected};").ok()?;
                    arms.push(arm);
                }
                writeln!(output, "    var branch: {ty};\n    if {} {{ {} }} else {{ {} }}", reference(condition), arms[0], arms[1]).ok()?;
                "branch".into()
            } else if id.starts_with("get_") || id.starts_with("const_") || id == "isdefined" {
                // A nullary instruction can load its value in place of the first four operands
                let mut constant = |shader: &mut Self, value: &Value| {
                    if schedule.is_none() {
                        return shader.constant(value);
                    }

                    literal = Some(u32::try_from(shader.constants.len()).ok()?);
                    shader.push_constant(value)?;
                    Some(pattern_bindings::unpack(ValueType::of(value)?, "args"))
                };
                let system = super::SystemVariable::named(name).is_some();
                if id == "isdefined" && !system {
                    let fallback = if depth > 0 {
                        "false".into()
                    } else if frame.variables.contains_key(name) {
                        if modes { self.binding(name, true).unwrap_or_else(|| "true".into()) } else { "true".into() }
                    } else if !modes {
                        self.binding(name, false).unwrap_or_else(|| "false".into())
                    } else {
                        "false".into()
                    };
                    bindings.defined(name, fallback)
                } else if id.starts_with("get_") && !system {
                    let fallback =
                        match operation::evaluate(op, &[], &mut BTreeMap::new(), &mut crate::random::FunctionRandom::default(), frame, None, None) {
                            Ok(value) => constant(self, &value)?,
                            Err(_) => self.missing_value(name, kind),
                        };
                    let inherited = self.scoped_value(name, kind, modes, frame.scope.uses_seed_words(), fallback);
                    bindings.read(&mut output, name, kind, inherited)?
                } else if id.starts_with("get_")
                    && !modes
                    && let Some(value) = match (name, kind) {
                        ("$pos", ValueType::Float2) => Some("visit.center"),
                        ("$depth", ValueType::Float) => Some("f32(visit.depth)"),
                        ("$depthpow2", ValueType::Float) => Some("visit.extent"),
                        ("$number", ValueType::Float) => Some("f32(visit.number)"),
                        _ => None,
                    }
                {
                    value.into()
                } else {
                    let value =
                        operation::evaluate(op, &[], &mut BTreeMap::new(), &mut crate::random::FunctionRandom::default(), frame, None, None).ok()?;
                    constant(self, &value)?
                }
            } else {
                let call = op.call.as_ref();
                let plan = call.and_then(|call| call.pattern_arguments.as_ref());
                let inputs = plan.map_or(op.inputs.as_slice(), |plan| &plan.registers);
                pending.extend_from_slice(inputs);
                for (slot, &input) in inputs.iter().enumerate() {
                    let kind = ValueType::from_code(program.instructions.get(input)?.type_code)?;
                    let operand = schedule.as_ref().and_then(|_| PatternSchedule::operand(kind, slot)).unwrap_or_else(|| reference(input));
                    writeln!(output, "    let a{slot} = {operand};").ok()?;
                }
                let kinds =
                    inputs.iter().map(|&input| ValueType::from_code(program.instructions.get(input)?.type_code)).collect::<Option<Vec<_>>>()?;
                if id == "set" {
                    bindings.assign(&mut output, name, kind)?;
                    "a0".into()
                } else if let Some(call) = call {
                    let target = plan.map(|plan| &plan.target);
                    if matches!(target, Some(PatternTarget::ReturnedChannels)) {
                        let operands = (0..inputs.len()).map(|slot| format!("a{slot}")).collect::<Vec<_>>().join(", ");
                        format!("{ty}({operands})")
                    } else {
                        let mut child = bindings.child();
                        // A pure leaf needs only its arguments and constant row. Intern its typed body
                        let share = !call.exports
                            && call.pattern_access == super::function_call::PatternAccess::Arguments
                            && call.program.sequence_prefixes.is_empty()
                            && call
                                .program
                                .instructions
                                .iter()
                                .all(|op| op.call.is_none() && !matches!(op.definition.id, "set" | "while" | "ifelse"));
                        let child_prefix = self.program_prefix();
                        let mut parameters = String::new();
                        let mut call_args = Vec::new();
                        for (slot, (name, default)) in call.defaults.iter().enumerate() {
                            let ty = shader_type(ValueType::of(default)?);
                            let parameter = if share {
                                write!(parameters, ", arg{slot}: {ty}").ok()?;
                                format!("arg{slot}")
                            } else {
                                let parameter = format!("{child_prefix}_arg{slot}");
                                writeln!(self.source, "var<private> {parameter}: {ty};").ok()?;
                                parameter
                            };
                            if let Some(PatternTarget::PackedArgument { width, lanes }) = target {
                                let [formal] = call.inputs.as_slice() else { return None };
                                if formal == name {
                                    let components = lanes[..*width].iter().map(|slot| slot.map_or("0.0".into(), |slot| format!("a{slot}")));
                                    call_args.push((parameter.clone(), format!("{ty}({})", components.collect::<Vec<_>>().join(", "))));
                                    child.arguments.insert(name.clone(), (parameter, ValueType::of(default)?, call.inputs.contains(name)));
                                    continue;
                                }
                            }
                            let position = (0..inputs.len()).find(|&slot| {
                                let arg = match target {
                                    Some(PatternTarget::Arguments(slots)) => slots.get(slot).copied(),
                                    Some(PatternTarget::PackedArgument { .. }) => None,
                                    _ => Some(slot),
                                };
                                arg.and_then(|arg| call.inputs.get(arg)) == Some(name)
                            });
                            let value = match position {
                                Some(slot) if kinds[slot] == ValueType::of(default)? => format!("a{slot}"),
                                Some(_) => return None,
                                None => self.constant(default)?,
                            };
                            call_args.push((parameter.clone(), value));
                            child.arguments.insert(name.clone(), (parameter, ValueType::of(default)?, call.inputs.contains(name)));
                        }
                        let mut arguments = String::new();
                        if share {
                            let offset = self.constants.len();

                            // A short call has room for the constant offset after the register indices
                            if schedule.is_some() && PatternSchedule::fits_call_base(inputs) {
                                call_base = Some(u32::try_from(offset).ok()?);
                                arguments = "args.w".into();
                            } else {
                                arguments = self.constant_index(offset);
                            }

                            for (_, value) in call_args {
                                write!(arguments, ", {value}").ok()?;
                            }
                            self.leaf = Some((offset, format!("call_base: u32{parameters}")));
                        } else {
                            for (parameter, value) in call_args {
                                writeln!(output, "    {parameter} = {value};").ok()?;
                            }
                        }

                        let function = super::with_call_stack(|| self.emit_program(&call.program, frame, modes, &mut child, depth + 1))?;
                        writeln!(output, "    let returned = {function}({arguments});").ok()?;
                        if call.exports {
                            for (name, (source, _)) in &child.writes {
                                let (target, _) = bindings.writes.get(name)?;
                                writeln!(output, "    if {source}.kind != 0u {{ {target} = {source}; }}").ok()?;
                            }
                        }
                        "returned".into()
                    }
                } else if matches!(id, "samplelum" | "samplecol") && kinds == [ValueType::Float2] {
                    let [slot, filter, ..] = op.value.as_ref().map(value_type::integers).transpose().ok()?.unwrap_or([0; 4]);
                    let slot = u32::try_from(slot).ok()?;
                    let mode = match filter {
                        0 => 2,
                        2 => 0,
                        3 => 1,
                        _ => 3,
                    };
                    if slot < crate::MAX_IMAGE_INPUTS as u32 {
                        self.sampled_slots.insert(slot as usize);
                        if id == "samplelum" {
                            format!("pattern_gray({slot}u, a0, {mode}u)")
                        } else {
                            format!("pattern_sample({slot}u, a0, {mode}u)")
                        }
                    } else if id == "samplelum" {
                        "0.0".into()
                    } else {
                        "vec4f(0.0)".into()
                    }
                } else {
                    arithmetic(op, kind, &kinds, frame.scope.uses_seed_words())?
                }
            };
            if let Some(schedule) = &mut schedule {
                let mut body = output.split_off(start);
                let packed = pattern_bindings::pack(kind, "computed");
                writeln!(body, "    let computed: {ty} = {expression};\n    values[pc] = {packed};").ok()?;
                schedule.operation(&mut self.constants, index, &pending[dependencies..], literal, call_base, body)?;
            } else if straight {
                writeln!(output, "    {prefix}_value{index} = {expression};\n    }}").ok()?;
                statements.insert(index, (pending[dependencies..].to_vec(), output.split_off(start)));
            } else {
                writeln!(
                    output,
                    "    let result: {ty} = {expression};\n    {prefix}_done{index} = true;\n    {prefix}_value{index} = result;\n    return result;\n}}"
                )
                .ok()?;
            }
        }
        for index in loops {
            writeln!(output, "fn {prefix}_clear{index}() {{").ok()?;
            for &register in &program.instructions.get(index)?.control_registers {
                if *emitted.get(register)? {
                    writeln!(output, "    {prefix}_done{register} = false;").ok()?;
                }
            }
            writeln!(output, "}}").ok()?;
        }
        let ty = shader_type(ValueType::from_code(program.output_type())?);
        let signature = self.leaf.as_ref().map_or("", |(_, signature)| signature.as_str());
        writeln!(output, "fn {prefix}({signature}) -> {ty} {{").ok()?;
        for (index, _) in emitted.iter().enumerate().filter(|(_, seen)| !straight && !scheduled && **seen) {
            writeln!(output, "    {prefix}_done{index} = false;").ok()?;
        }
        for index in prefixes {
            writeln!(output, "    {prefix}_seen{index} = false;").ok()?;
        }
        for (variable, _) in bindings.writes.values() {
            writeln!(output, "    {variable}.kind = 0u;").ok()?;
        }
        if depth == 0 {
            writeln!(output, "    loop_budget = {}u;", super::program::MAX_EVALUATION_STEPS.max(program.straight_line_steps)).ok()?;
            if !modes {
                self.begin_property(bindings, &mut output)?;
            }
        }
        if let Some(schedule) = schedule {
            let offset = self.constant_index(self.constants.len());
            schedule.emit(&mut self.constants, program, &mut output, &offset)?;
        } else if straight {
            let mut work = vec![(program.output, false)];
            while let Some((index, ready)) = work.pop() {
                if ready {
                    output.push_str(&statements.remove(&index)?.1);
                } else if let Some((inputs, _)) = statements.get(&index) {
                    work.push((index, true));
                    work.extend(inputs.iter().rev().map(|&input| (input, false)));
                }
            }
            writeln!(output, "    let result = {prefix}_value{};", program.output).ok()?;
        } else {
            writeln!(output, "    let result = {prefix}_r{}();", program.output).ok()?;
        }
        if depth == 0 && !modes {
            self.finish_property(bindings, &mut output)?;
        }
        writeln!(output, "    return result;\n}}").ok()?;
        if self.leaf.take().is_some() {
            if let Some(name) = self.leaf_functions.get(&output) {
                return Some(name.clone());
            }

            let name = self.program_prefix();
            self.programs += 1;
            self.source.push_str(&output.replace("pattern_helper", &name));
            self.leaf_functions.insert(output, name.clone());
            return Some(name);
        }

        self.source.push_str(&output);
        Some(prefix)
    }
}

#[allow(clippy::cognitive_complexity, reason = "one arm for each operation, moved as is from MaterialCraft")]
fn arithmetic(op: &super::instruction::Instruction, kind: ValueType, args: &[ValueType], seed: bool) -> Option<String> {
    use ValueType::{Boolean, Float, Float2, Integer};
    let id = op.definition.id;
    let ty = shader_type(kind);
    let n = lanes(kind);
    let flush = |name: &str, width| if op.literal { name.into() } else { format!("value_flush{width}({name})") };
    let scalar = |slot: usize, lane: usize| if lanes(args[slot]) == 1 { format!("a{slot}") } else { format!("a{slot}[{lane}]") };
    let components = |expression: &dyn Fn(String, String) -> String| {
        let expressions =
            (0..n).map(|lane| expression(scalar(0, lane), if args.len() > 1 { scalar(1, lane) } else { String::new() })).collect::<Vec<_>>();
        format!("{ty}({})", expressions.join(", "))
    };
    let is_float = |kind| matches!(kind, Float | Float2 | ValueType::Float3 | ValueType::Float4);
    let floating = is_float(kind);
    let arithmetic = match (id, args) {
        ("passthrough", [a]) if *a == kind => "a0".into(),
        ("rand", []) if kind == Float => "pattern_rand()".into(),
        ("rand", [a]) if floating && *a == kind => components(&|a, _| format!("pattern_rand() * {a}")),

        // The compiler supplies the unit draw as the second operand for a scaled random value
        ("rand", [a, b]) if floating && *a == kind && *b == kind => "a1 * a0".into(),
        ("add", [Float, Float]) if kind == Float && seed && !op.literal => "value_flush1(bitcast<f32>(bitcast<u32>(a0) + bitcast<u32>(a1)))".into(),
        ("add", [Integer, Integer]) if kind == Integer && seed && !op.literal => "a0 + a1".into(),
        ("add" | "sub" | "mul" | "div" | "mod", [a, b]) if integer(kind) && *a == kind && *b == kind => {
            components(&|a, b| format!("checked_{id}({a}, {b})"))
        }
        ("neg" | "abs", [a]) if integer(kind) && *a == kind => components(&|a, _| format!("checked_{id}({a})")),
        ("div", [a, b]) if floating && *a == kind && *b == kind => {
            let quotient = components(&|a, b| format!("pattern_divide({}, {})", flush(&a, 1), flush(&b, 1)));
            flush(&quotient, n)
        }
        ("add" | "sub" | "mul" | "mulscalar", [a, b]) if floating && *a == kind && (*b == kind || id == "mulscalar" && *b == Float) => {
            let operator = match id {
                "add" => "+",
                "sub" => "-",
                _ => "*",
            };
            flush(&format!("({} {operator} {})", flush("a0", n), flush("a1", lanes(*b))), n)
        }
        ("mod", [a, b]) if floating && *a == kind && *b == kind => components(&|a, b| format!("pattern_mod({a}, {b}, {})", op.literal)),
        ("dot", [a, b]) if *a == *b && kind == Float => {
            (0..lanes(*a)).map(|lane| format!("pattern_product({}, {})", scalar(0, lane), scalar(1, lane))).collect::<Vec<_>>().join(" + ")
        }
        ("atan2", [Float2]) if kind == Float => if op.literal { "atan2(a0.y, a0.x)" } else { "pattern_atan2(a0)" }.into(),
        ("log" | "exp" | "pow2", [a]) if floating && *a == kind => components(&|a, _| format!("pattern_{id}({a})")),
        ("log2", [a]) if floating && *a == kind => components(&|a, _| format!("pattern_log({a}) / 0.69314718056")),
        ("pow", [a, b]) if floating && *a == kind && *b == kind => components(&|a, b| format!("pattern_pow({a}, {b})")),
        ("lerp", [a, b, t]) if *a == kind && *b == kind && (*t == kind || *t == Float) && floating => {
            // Pattern interpolation rounds its product before adding the first endpoint
            let terms =
                (0..n).map(|lane| format!("stored_scalar(({} - {}) * {})", scalar(1, lane), scalar(0, lane), scalar(2, lane))).collect::<Vec<_>>();
            format!("a0 + {ty}({})", terms.join(", "))
        }
        ("neg", [a]) if *a == kind && floating => "-a0".into(),
        ("abs" | "floor" | "ceil", [a]) if *a == kind && floating => format!("{id}(a0)"),
        ("min" | "max", [a, b]) if *a == kind && *b == kind && (floating || integer(kind)) => format!("{id}(a0, a1)"),
        ("sqrt", [a]) if floating && *a == kind => components(&|a, _| format!("pattern_sqrt({a}, {})", op.literal)),
        ("sin" | "cos" | "tan", [a]) if floating && *a == kind && op.literal => format!("{id}(a0)"),
        ("sin" | "cos", [a]) if floating && *a == kind => components(&|a, _| format!("pattern_trig({a}, {})", id == "cos")),
        ("tan", [a]) if floating && *a == kind => components(&|a, _| format!("pattern_trig({a}, false) / pattern_trig({a}, true)")),
        ("cartesian", [Float, Float]) if kind == Float2 && op.literal => "a0 * vec2f(cos(a1), sin(a1))".into(),
        ("cartesian", [Float, Float]) if kind == Float2 && !op.literal => "a0 * vec2f(pattern_trig(a1, true), pattern_trig(a1, false))".into(),
        ("tofloat", [Integer]) if kind == Float => if op.literal { "f32(bitcast<u32>(a0))" } else { "f32(a0)" }.into(),
        ("tofloat2" | "tofloat3" | "tofloat4", [a]) if floating && integer(*a) && lanes(*a) == n => format!("{ty}(a0)"),
        ("toint1", [Float]) if kind == Integer && seed && !op.literal => "pattern_seed_word(a0)".into(),
        ("toint1" | "toint2" | "toint3" | "toint4", [a]) if integer(kind) && !integer(*a) && lanes(*a) == n => {
            components(&|a, _| format!("checked_to_int({a})"))
        }
        ("eq" | "noteq", [a, b]) if *a == *b && lanes(*a) > 1 && kind == Boolean => if id == "eq" { "all(a0 == a1)" } else { "any(a0 != a1)" }.into(),
        ("and" | "or", [Boolean, Boolean]) if kind == Boolean => format!("a0 {} a1", if id == "and" { "&&" } else { "||" }),
        ("not", [Boolean]) if kind == Boolean => "!a0".into(),
        ("eq" | "noteq" | "gt" | "gteq" | "lr" | "lreq", [a, b]) if *a == *b && lanes(*a) == 1 && kind == Boolean => {
            // Interned strings support equality only. Their IDs carry no lexical order
            if *a == ValueType::String && !matches!(id, "eq" | "noteq") {
                return None;
            }

            let operator = match id {
                "eq" => "==",
                "noteq" => "!=",
                "gt" => ">",
                "gteq" => ">=",
                "lr" => "<",
                _ => "<=",
            };
            let convert = |name: &str| {
                if *a == Boolean {
                    format!("u32({name})")
                } else if *a == Integer && op.literal && !matches!(id, "eq" | "noteq") {
                    format!("bitcast<u32>({name})")
                } else {
                    name.into()
                }
            };
            format!("{} {operator} {}", convert("a0"), convert("a1"))
        }
        (id, [a, b])
            if matches!(id, "vector2" | "vector3" | "vector4" | "ivector2" | "ivector3" | "ivector4")
                && lanes(*a) + lanes(*b) == n
                && integer(*a) == integer(kind)
                && integer(*b) == integer(kind)
                && !args.contains(&Boolean) =>
        {
            format!("{ty}(a0, a1)")
        }
        (id, [a]) if id.contains("swizzle") && ((floating && is_float(*a)) || (integer(kind) && integer(*a))) => {
            let swizzle = op.value.as_ref().map(value_type::integers).transpose().ok()?.unwrap_or([0; 4]);
            let values = swizzle[..n]
                .iter()
                .map(|&lane| {
                    let lane = usize::try_from(lane).ok().filter(|lane| *lane < 4)?;
                    Some(if lane >= lanes(*a) {
                        if integer(kind) { "0".into() } else { "0.0".into() }
                    } else if lanes(*a) == 1 {
                        "a0".into()
                    } else {
                        format!("a0[{}]", lane)
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            format!("{ty}({})", values.join(", "))
        }
        _ => return None,
    };
    Some(arithmetic)
}

fn emit_prefixes(program: &ProgramCode, prefix: &str, pending: &mut Vec<usize>, output: &mut String) -> Option<BTreeSet<usize>> {
    use super::sequence_prefix::Visit;
    let mut emitted = BTreeSet::new();
    if program.sequence_prefixes.is_empty() {
        return Some(emitted);
    }

    // Only effects observable from a later expression consume random draws
    let mut work = program
        .instructions
        .iter()
        .filter_map(|op| match (op.definition.id, op.inputs.as_slice()) {
            ("sequence", &[first, _]) => Some(first),
            _ => None,
        })
        .collect::<Vec<_>>();
    while let Some(index) = work.pop() {
        if !emitted.insert(index) {
            continue;
        }

        let op = program.instructions.get(index)?;
        pending.push(index);
        writeln!(
            output,
            "var<private> {prefix}_seen{index}: bool;
fn {prefix}_prefix{index}() {{
    if {prefix}_seen{index} || {prefix}_done{index} {{ return; }}
    {prefix}_seen{index} = true;"
        )
        .ok()?;
        match program.sequence_prefixes.get(index).copied().unwrap_or(Visit::Value) {
            Visit::Skip => {}
            Visit::Value => writeln!(output, "    _ = {prefix}_r{index}();").ok()?,
            Visit::Inputs => {
                for &input in &op.inputs {
                    work.push(input);
                    writeln!(output, "    {prefix}_prefix{input}();").ok()?;
                }
            }
            Visit::Branch => {
                let &[condition, yes, no] = op.inputs.as_slice() else { return None };
                pending.push(condition);
                writeln!(output, "    if {prefix}_r{condition}() {{").ok()?;
                for (take_true, selected) in [(true, yes), (false, no)] {
                    if !take_true {
                        writeln!(output, "    }} else {{").ok()?;
                    }
                    let mut inputs = program.pattern_branches.get(&index).map_or(Vec::new(), |branches| branches.skipped(take_true).to_vec());
                    inputs.insert(if take_true { 0 } else { inputs.len() }, selected);
                    for input in inputs {
                        work.push(input);
                        writeln!(output, "        {prefix}_prefix{input}();").ok()?;
                    }
                }
                writeln!(output, "    }}").ok()?;
            }
        }
        writeln!(output, "}}").ok()?;
    }
    Some(emitted)
}
