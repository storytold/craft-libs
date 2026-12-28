/// Host-observed work for a completed device operation. Upload bytes count the input plane;
/// the immutable normalization table, uniforms and sampling tables are separate.
#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlurExecution {
    pub adapter: String,
    pub dispatches: u32,
    pub input_upload_bytes: u64,
    /// Bytes of distinct input planes that were already resident on the device.
    pub reused_input_bytes: u64,
    /// Bytes copied between device buffers before a kernel could read them.
    pub device_copy_bytes: u64,
    pub readback_bytes: u64,
    pub window_uploads: u32,
    pub setup_ms: f64,
    pub encode_ms: f64,
    pub submit_to_host_ms: f64,
    /// Device timestamp interval from the first reduction through the last filter pass.
    pub device_pass_ms: Option<f64>,
}

impl BlurExecution {
    /// Include the work of another submission on this adapter.
    pub fn include(&mut self, execution: Self) {
        self.dispatches += execution.dispatches;
        self.input_upload_bytes += execution.input_upload_bytes;
        self.reused_input_bytes += execution.reused_input_bytes;
        self.device_copy_bytes += execution.device_copy_bytes;
        self.readback_bytes += execution.readback_bytes;
        self.window_uploads += execution.window_uploads;
        self.setup_ms += execution.setup_ms;
        self.encode_ms += execution.encode_ms;
        self.submit_to_host_ms += execution.submit_to_host_ms;
        self.device_pass_ms = self.device_pass_ms.zip(execution.device_pass_ms).map(|(a, b)| a + b);
    }
}

pub(crate) fn accumulate_execution(total: &mut Option<BlurExecution>, execution: BlurExecution) {
    if let Some(total) = total {
        total.include(execution);
    } else {
        *total = Some(execution);
    }
}
