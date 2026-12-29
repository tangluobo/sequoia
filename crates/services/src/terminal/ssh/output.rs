//! Bounded terminal delivery. Small packets share a slot until the UI reads it.
use super::Output;
use std::{collections::VecDeque, sync::Mutex};
use tokio::sync::Notify;

pub(super) const STREAM_CHUNK: usize = 4096;
const SLOTS: usize = 32;

#[derive(Default)]
pub(super) struct Buffer {
    queue: Mutex<VecDeque<Output>>,
    available: Notify,
}

impl Buffer {
    pub(super) fn pop(&self) -> Option<Output> {
        let output = self.queue.lock().unwrap().pop_front();
        if output.is_some() {
            self.available.notify_one();
        }
        output
    }

    /// Returns whether the consumer needs a wakeup.
    pub(super) fn try_push(&self, output: Output) -> Result<bool, Output> {
        let mut queue = self.queue.lock().unwrap();
        if let Output::Stream(bytes) = &output
            && let Some(Output::Stream(tail)) = queue.back_mut()
            && tail.len() + bytes.len() <= STREAM_CHUNK
        {
            tail.extend_from_slice(bytes);
            return Ok(false);
        }
        if queue.len() == SLOTS {
            return Err(output);
        }
        let wake = queue.is_empty();
        queue.push_back(output);
        Ok(wake)
    }

    pub(super) async fn push(&self, mut output: Output) -> bool {
        loop {
            let ready = self.available.notified();
            tokio::pin!(ready);
            // Register before checking capacity so simultaneous diagnostic
            // writers cannot miss a wakeup when the UI consumes several slots.
            ready.as_mut().enable();
            match self.try_push(output) {
                Ok(wake) => return wake,
                Err(pending) => output = pending,
            }
            ready.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn output_batches_are_bounded_ordered_and_wake_on_empty_transition() {
        let queue = Buffer::default();
        assert!(queue.push(Output::Stream(vec![b'\r'])).await);
        assert!(!queue.push(Output::Stream(vec![b'\n'])).await);
        assert!(!queue.push(Output::Diagnostic(b"diagnostic".to_vec())).await);
        assert!(!queue.push(Output::Stream(b"prompt".to_vec())).await);
        assert!(matches!(queue.pop(), Some(Output::Stream(bytes)) if bytes == b"\r\n"));
        assert!(matches!(queue.pop(), Some(Output::Diagnostic(bytes)) if bytes == b"diagnostic"));
        assert!(matches!(queue.pop(), Some(Output::Stream(bytes)) if bytes == b"prompt"));
        assert!(queue.pop().is_none());

        for _ in 0..SLOTS {
            queue
                .try_push(Output::Stream(vec![0; STREAM_CHUNK]))
                .ok()
                .unwrap();
        }
        assert!(queue.try_push(Output::Stream(vec![1])).is_err());
        let writer = queue.push(Output::Stream(vec![1]));
        tokio::pin!(writer);
        tokio::select! {
            biased;
            _ = &mut writer => panic!("the buffer allowed an extra slot"),
            _ = tokio::task::yield_now() => {}
        }
        assert!(queue.pop().is_some());
        assert!(!writer.await);
    }
}
