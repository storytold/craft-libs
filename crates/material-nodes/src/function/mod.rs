//! Native function primitives, compilation and bounded evaluation

// Repeated calls may expand the same body exponentially during compilation.
const MAX_REPEATED_INSTRUCTIONS: usize = 131_072;

/// Nested function calls use the current thread and obtain more stack only as needed.
fn with_call_stack<T>(call: impl FnOnce() -> T) -> T {
    stacker::maybe_grow(96 * 1024, 1024 * 1024, call)
}

// Keep absent loop limits aligned with fresh-node defaults
const DEFAULT_LOOP_LIMIT: i32 = 32;

mod arithmetic;
mod assigned_product;
mod binary_exponential;
mod branch_assignments;
mod branch_inputs;
mod canonical_graph;
mod catalog;
mod compile;
mod constant_arithmetic;
mod evaluation_context;
mod evaluation_state;
mod evaluation_step;
mod fixed_point;
mod function_call;
mod function_definition;
mod function_scope;
mod gpu_function;
mod gpu_function_binding;
mod gpu_function_output;
mod inferred_type;
mod instruction;
mod loop_sum;
mod node_interface;
mod node_types;
mod operation;
mod output;
mod pattern_channel_operations;
mod pattern_expression;
mod pattern_shader;
mod pixel_condition;
mod pixel_shader;
mod processor;
mod product_sum;
mod program;
mod program_cache;
mod program_code;
mod program_key;
mod reciprocal;
mod resolve_instances;
mod returned_product;
mod sequence_prefix;
mod square_root;
mod system_variable;
mod trigonometry;
mod unconnected_input;
#[cfg(test)]
#[path = "unconnected.test.rs"]
mod unconnected_tests;
pub mod value_type;
mod vector;
mod warnings;

pub(crate) use arithmetic::flush_subnormal;
pub use binary_exponential::gpu_coefficients as gpu_exp2_coefficients;
pub(crate) use binary_exponential::{exp2 as pixel_exp2, signed_pixel_power};
pub use catalog::{FUNCTIONS, default_value, definition};
pub use compile::{compile, compile_pixel, compile_with_literal_inputs};
pub use evaluation_context::EvaluationContext;
pub use evaluation_state::EvaluationState;
pub(crate) use fixed_point::truncate_float;
pub use function_definition::FunctionDefinition;
pub use function_scope::FunctionScope;
pub use gpu_function::{GpuFunction, compile_gpu_function, gpu_parameter};
pub use gpu_function_binding::GpuFunctionBinding;
pub use gpu_function_output::GpuFunctionOutput;
pub use node_interface::{graph_ports, input_identifiers, node_label};
pub use node_types::node_types;
pub use output::{can_be_output, output_node};
pub(crate) use pattern_expression::PatternExpression;
pub(crate) use pattern_shader::PatternShader;
pub use pixel_shader::{PixelShader, compile_pixel_shader};
pub(crate) use processor::pixel_processor;
pub use processor::{pixel_processor_sliced, pixel_processor_with_dependencies, pixel_processor_with_executor};
pub use program::{Program, ValueImageSampler};
pub(crate) use program_cache::ProgramCache;
pub(crate) use program_code::ProgramCode;
pub(crate) use program_key::ProgramKey;
pub(crate) use reciprocal::divide as pixel_divide;
pub use reciprocal::gpu_coefficients as gpu_reciprocal_coefficients;
pub use resolve_instances::{InstanceResolver, resolve_instances};
pub(crate) use square_root::evaluate as pixel_sqrt;
pub use square_root::gpu_coefficients as gpu_square_root_coefficients;
pub use system_variable::SystemVariable;
pub use trigonometry::gpu_rotation_coefficients;
pub(crate) use trigonometry::{pixel_sin_cos, uniform_sin_cos_turns};
pub use warnings::warnings;

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "system_variable.test.rs"]
mod system_variable_tests;
