    var todo: array<u32, {count}>;
    var ready: array<bool, {count}>;
    var values: array<vec4u, {count}>;
    var top = 0u;
    todo[0] = {root}u;
    loop {{
        let pc = todo[top];
        // Each row contains the opcode, operand offset and the lengths of the two input lists
        let op = constants[{offset} + pc];
        let args = constants[op.y];
        var first = 0u;
        var end = op.z;
        var chosen = 0u;
        // A nonempty second list denotes a branch. Run the condition before choosing its list
        if op.w != 0u {{
            if !ready[args.x] {{ top++; todo[top] = args.x; continue; }}
            let yes = values[args.x].x != 0u;
            first = select(1u + op.z, 1u, yes);
            end = first + select(op.w, op.z, yes);
            chosen = select(end - 1u, 1u, yes);
        }}

        // Resume this instruction when its first missing dependency has completed
        var input = first;
        while input < end {{
            let reg = constants[op.y + input / 4u][input % 4u];
            if !ready[reg] {{ top++; todo[top] = reg; break; }}
            input++;
        }}
        if input < end {{ continue; }}

        if op.w != 0u {{
            values[pc] = values[constants[op.y + chosen / 4u][chosen % 4u]];
        }} else {{
            switch op.x {{
{cases}
                default: {{ invalid = true; }}
            }}
        }}
        ready[pc] = true;
        if top == 0u || invalid {{ break; }}
        top -= 1u;
    }}
    let result = {result};
