use serde::Serialize;
use serde_json::Value;
use std::sync::Arc;

#[derive(Clone, Default)]
pub struct AppHandle {
    emitter: Option<Arc<dyn Fn(&str, Value) + Send + Sync>>,
}

impl AppHandle {
    pub fn new<F>(f: F) -> Self
    where
        F: Fn(&str, Value) + Send + Sync + 'static,
    {
        Self {
            emitter: Some(Arc::new(f)),
        }
    }

    pub fn emit<T: Serialize>(&self, event: &str, payload: T) -> Result<(), String> {
        if let Some(cb) = &self.emitter {
            let val = serde_json::to_value(payload).map_err(|e| e.to_string())?;
            cb(event, val);
        }
        Ok(())
    }
}
