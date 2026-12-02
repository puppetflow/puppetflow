#![recursion_limit = "512"]

mod app;
pub mod config;
mod console;
pub mod dto;
pub mod enums;
pub mod http;
pub mod mail;
pub mod models;
pub mod policies;
pub mod proprietary;
pub mod routes;
pub mod rules;
#[path = "../database/seeders/mod.rs"]
pub mod seeders;
pub mod services;
pub mod support;
pub mod testing;

pub use app::{configure, create, run};
