use super::App;
use crate::{
    app::BoxFuture,
    updater::{
        transport::{Body, Chunk, Response, Transport},
        Error,
    },
};
use std::sync::Arc;
use url::Url;

impl App {
    /// Script update replies without changing the manifest or signature verifier.
    /// Tests call this on a newly opened, configured app before sharing it.
    pub fn script_updates(&mut self, manifest: Vec<u8>, package: &'static [u8]) {
        let state = Arc::get_mut(&mut self.updater).expect("updater is not running");
        let client = Arc::get_mut(state.client.as_mut().expect("configured updater"))
            .expect("updater client is not shared");
        client.set_transport(Script { manifest, package });
    }
}

struct Script {
    manifest: Vec<u8>,
    package: &'static [u8],
}

struct Bytes(Option<Vec<u8>>);

impl Body for Bytes {
    fn chunk(&mut self) -> BoxFuture<'_, Result<Option<Chunk>, Error>> {
        Box::pin(async { Ok(self.0.take().map(|bytes| Box::new(bytes) as Chunk)) })
    }
}

impl Transport for Script {
    fn get<'a>(
        &'a self,
        _url: &'a Url,
        accept: &'static str,
    ) -> BoxFuture<'a, Result<Response, Error>> {
        Box::pin(async move {
            let bytes = match accept {
                "application/json" => self.manifest.clone(),
                "application/octet-stream" => self.package.to_vec(),
                _ => return Err(Error::Network),
            };
            Ok(Response::Body {
                encoding: Vec::new(),
                length: Some(bytes.len() as u64),
                body: Box::new(Bytes(Some(bytes))),
            })
        })
    }
}
