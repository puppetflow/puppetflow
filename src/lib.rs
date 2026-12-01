#![recursion_limit = "512"]

mod app;
pub mod config;
mod console;
pub mod enums;
pub mod http;
pub mod models;
pub mod proprietary;
pub mod routes;
#[path = "../database/seeders/mod.rs"]
pub mod seeders;
pub mod support;
pub mod testing;

pub use app::{configure, create};
