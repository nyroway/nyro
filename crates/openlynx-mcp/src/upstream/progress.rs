use futures::future::BoxFuture;
use rmcp::{
    RoleClient, RoleServer,
    model::*,
    service::Peer,
    transport::{Transport, WorkerTransport, worker::Worker},
};

/// Relay progress before the SDK dispatches notifications and results on separate tasks.
pub(super) struct ProgressTransport<W: Worker<Role = RoleClient>> {
    inner: WorkerTransport<W>,
    peer: Peer<RoleServer>,
    method: &'static str,
    client_token: Option<ProgressToken>,
    upstream_token: Option<ProgressToken>,
    forwarding: Option<BoxFuture<'static, ()>>,
}

impl<W: Worker<Role = RoleClient>> ProgressTransport<W> {
    pub(super) fn new(
        inner: WorkerTransport<W>,
        peer: Peer<RoleServer>,
        method: &'static str,
        client_token: Option<ProgressToken>,
    ) -> Self {
        Self {
            inner,
            peer,
            method,
            client_token,
            upstream_token: None,
            forwarding: None,
        }
    }
}

impl<W: Worker<Role = RoleClient>> Transport<RoleClient> for ProgressTransport<W> {
    type Error = W::Error;

    fn send(
        &mut self,
        message: ClientJsonRpcMessage,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
        // A call can issue discovery and tool-list requests before the public operation.
        if let JsonRpcMessage::Request(request) = &message {
            self.upstream_token = if request.request.method() == self.method {
                request.request.get_meta().get_progress_token()
            } else {
                None
            };
        }
        self.inner.send(message)
    }

    async fn receive(&mut self) -> Option<ServerJsonRpcMessage> {
        loop {
            // The SDK can cancel and poll receive again while a notification is being sent.
            if let Some(forwarding) = &mut self.forwarding {
                forwarding.await;
                self.forwarding = None;
            }
            let message = self.inner.receive().await?;
            let JsonRpcMessage::Notification(JsonRpcNotification {
                notification: ServerNotification::ProgressNotification(progress),
                ..
            }) = message
            else {
                return Some(message);
            };
            if let Some(client_token) = &self.client_token
                && self.upstream_token.as_ref() == Some(&progress.params.progress_token)
            {
                let mut params = progress.params;
                params.progress_token = client_token.clone();
                let peer = self.peer.clone();
                self.forwarding = Some(Box::pin(async move {
                    let _ = peer.notify_progress(params).await;
                }));
            }
        }
    }

    async fn close(&mut self) -> Result<(), Self::Error> {
        self.forwarding = None;
        // A worker blocked on its full output queue cannot observe cancellation until drained.
        self.inner.cancel_token().cancel();
        while self.inner.receive().await.is_some() {}
        self.inner.close().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::transport::worker::{WorkerContext, WorkerQuitReason};
    use std::{io, time::Duration};
    use tokio::sync::oneshot;

    struct FullQueue(oneshot::Sender<()>);

    impl Worker for FullQueue {
        type Error = io::Error;
        type Role = RoleClient;
        fn err_closed() -> io::Error {
            io::Error::from(io::ErrorKind::BrokenPipe)
        }
        fn err_join(error: tokio::task::JoinError) -> io::Error {
            io::Error::other(error)
        }
        async fn run(
            self,
            mut context: WorkerContext<Self>,
        ) -> Result<(), WorkerQuitReason<io::Error>> {
            let progress: ServerJsonRpcMessage = serde_json::from_value(serde_json::json!({
                "jsonrpc":"2.0","method":"notifications/progress","params":{"progressToken":1,"progress":1}
            })).unwrap();
            for _ in 0..context.to_handler_tx.capacity() {
                context.send_to_handler(progress.clone()).await?;
            }
            self.0.send(()).unwrap();
            context.send_to_handler(progress).await?;
            context.cancellation_token.cancelled().await;
            Ok(())
        }
    }

    #[tokio::test]
    async fn closing_a_full_progress_queue_releases_the_worker() {
        struct Downstream;
        impl rmcp::ServerHandler for Downstream {}
        let mut service = rmcp::service::serve_directly(
            Downstream,
            (futures::sink::drain(), futures::stream::pending()),
            None,
        );
        let (full, ready) = oneshot::channel();
        let mut transport = ProgressTransport::new(
            WorkerTransport::spawn(FullQueue(full)),
            service.peer().clone(),
            "tools/call",
            None,
        );
        ready.await.unwrap();
        tokio::time::timeout(Duration::from_secs(1), transport.close())
            .await
            .expect("worker stuck sending to its full queue")
            .unwrap();
        service.close().await.unwrap();
    }
}
