//! エンジンプロセスの共有と終了(OS ごとの実装)。
//!
//! Windows は名前付き Job Object、Unix は `flock` とプロセスグループで、
//! 「そのエンジンを使う最後のプロセスが抜けたら、エンジンも終了させる」を実現する。

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub(crate) use unix::EngineJob;
#[cfg(windows)]
pub(crate) use windows::{resume_suspended_process, EngineJob};
