#![cfg(feature = "integration-tests")]

#[path = "integration/common/mod.rs"]
mod common;
#[path = "integration/core/mod.rs"]
mod core;
#[path = "support/internal.rs"]
mod internal;
#[path = "support/json_shop.rs"]
mod json_shop;
#[path = "support/plan_shop.rs"]
mod plan_shop;
