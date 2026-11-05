//! Backend-independent rules every command list must follow.

use crate::*;

#[derive(PartialEq, Clone, Copy, Debug)]
enum Pass {
    None,
    Render,
    Compute,
}

fn fail<T>(index: usize, msg: &str) -> Result<T> {
    Err(RhiError::Validation(format!("command {index}: {msg}")))
}

impl CommandList {
    /// Checks pass structure, pipeline state and capability use. `Device::submit` runs this.
    pub fn validate(&self, caps: &Capabilities) -> Result<()> {
        let mut pass = Pass::None;
        let mut pipeline_set = false;
        for (i, command) in self.commands.iter().enumerate() {
            let needs = |p: Pass, what: &str| {
                if pass == p {
                    Ok(())
                } else {
                    fail(i, &format!("{what} needs {p:?} pass, found {pass:?}"))
                }
            };
            let timestamps = |t: &Option<PassTimestamps>| {
                if t.is_some() && caps.timestamps == Timestamps::None {
                    fail(i, "pass timestamps are not supported")
                } else {
                    Ok(())
                }
            };
            match command {
                Command::BeginRenderPass(desc) => {
                    needs(Pass::None, "begin render pass")?;
                    timestamps(&desc.timestamps)?;
                    (pass, pipeline_set) = (Pass::Render, false);
                }
                Command::BeginComputePass(desc) => {
                    needs(Pass::None, "begin compute pass")?;
                    timestamps(&desc.timestamps)?;
                    (pass, pipeline_set) = (Pass::Compute, false);
                }
                Command::EndRenderPass => {
                    needs(Pass::Render, "end render pass")?;
                    pass = Pass::None;
                }
                Command::EndComputePass => {
                    needs(Pass::Compute, "end compute pass")?;
                    pass = Pass::None;
                }
                Command::SetRenderPipeline(_) => {
                    needs(Pass::Render, "set render pipeline")?;
                    pipeline_set = true;
                }
                Command::SetComputePipeline(_) => {
                    needs(Pass::Compute, "set compute pipeline")?;
                    pipeline_set = true;
                }
                Command::SetBindGroup { index, .. } => {
                    if pass == Pass::None {
                        return fail(i, "set bind group outside a pass");
                    }
                    if *index >= caps.limits.max_bind_groups {
                        return fail(i, "bind group index exceeds max_bind_groups");
                    }
                }
                Command::SetVertexBuffer { .. } | Command::SetIndexBuffer { .. } => {
                    needs(Pass::Render, "set vertex/index buffer")?
                }
                Command::Draw { .. }
                | Command::DrawIndexed { .. }
                | Command::DrawIndirect { .. }
                | Command::DrawIndexedIndirect { .. } => {
                    needs(Pass::Render, "draw")?;
                    if !pipeline_set {
                        return fail(i, "draw without a render pipeline");
                    }
                }
                Command::Dispatch { .. } | Command::DispatchIndirect { .. } => {
                    needs(Pass::Compute, "dispatch")?;
                    if !pipeline_set {
                        return fail(i, "dispatch without a compute pipeline");
                    }
                }
                Command::CopyBufferToBuffer { .. }
                | Command::CopyBufferToTexture { .. }
                | Command::CopyTextureToBuffer { .. }
                | Command::ClearBuffer { .. }
                | Command::Barrier { .. }
                | Command::ResolveQuerySet { .. } => {
                    needs(Pass::None, "transfer, barrier or query resolve")?
                }
                Command::WriteTimestamp { .. } => {
                    needs(Pass::None, "write timestamp")?;
                    if caps.timestamps != Timestamps::Anywhere {
                        return fail(i, "timestamps between commands are not supported");
                    }
                }
            }
        }
        if pass != Pass::None {
            return fail(self.commands.len(), &format!("{pass:?} pass is not closed"));
        }
        Ok(())
    }
}
