//! 核心逻辑层：纯函数与状态机，不引用窗口句柄、视图或计时器（计时由外层按 Effect 调度）。
pub mod anchor;
pub mod appearance;
pub mod identity;
pub mod stack;
pub mod uia_infer;
