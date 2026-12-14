//! Tests against real repositories built with the `git` binary.
#![cfg(unix)]

#[path = "capture/behaviour.rs"]
mod behaviour;
#[path = "capture/confinement.rs"]
mod confinement;
#[path = "capture/hostile.rs"]
mod hostile;
#[path = "capture/overlay.rs"]
mod overlay;
#[path = "capture/parity.rs"]
mod parity;
#[path = "capture/repository.rs"]
mod repository;
#[path = "capture/runner.rs"]
mod runner;
#[path = "capture/support.rs"]
mod support;
#[path = "capture/worktrees.rs"]
mod worktrees;
