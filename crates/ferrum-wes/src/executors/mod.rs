// SPDX-License-Identifier: Apache-2.0
//! Workflow engine implementations.

pub(crate) mod common;
pub mod cromwell;
pub mod cwltool;
pub mod nextflow;
pub mod slurm;
pub mod snakemake;
pub mod tes;
pub mod wdl;

pub use cromwell::CromwellExecutor;
pub use cwltool::CwltoolExecutor;
pub use nextflow::NextflowExecutor;
pub use slurm::{sacct_job, SlurmExecutor};
pub use snakemake::SnakemakeExecutor;
pub use tes::TesExecutorBackend;
