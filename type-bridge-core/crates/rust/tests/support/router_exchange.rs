//! The SDK's proxy route for live tests: every exchange goes to an
//! in-process `type-bridge-server` router.

use std::future::Future;
use std::pin::Pin;

use axum::Router;

use super::staged_live::call;

/// Sends each proxy exchange to the in-process router.
pub struct RouterExchange(pub Router);

impl type_bridge::ProxyExchange for RouterExchange {
    fn capabilities(
        &self,
    ) -> Pin<Box<dyn Future<Output = type_bridge::Result<Vec<u8>>> + Send + '_>> {
        Box::pin(async { Ok(call(&self.0, "GET", "/v3/capabilities", Vec::new()).await) })
    }

    fn exchange<'a>(
        &'a self,
        request: &'a [u8],
    ) -> Pin<Box<dyn Future<Output = type_bridge::Result<Vec<u8>>> + Send + 'a>> {
        Box::pin(async { Ok(call(&self.0, "POST", "/v3/staged", request.to_vec()).await) })
    }

    fn authority_fingerprint(
        &self,
    ) -> Pin<Box<dyn Future<Output = type_bridge::Result<Vec<u8>>> + Send + '_>> {
        Box::pin(async { Ok(call(&self.0, "GET", "/v3/authority/fingerprint", Vec::new()).await) })
    }

    fn schema_authority(
        &self,
    ) -> Pin<Box<dyn Future<Output = type_bridge::Result<Vec<u8>>> + Send + '_>> {
        Box::pin(async { Ok(call(&self.0, "GET", "/v3/authority", Vec::new()).await) })
    }
}
