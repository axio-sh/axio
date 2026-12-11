pub mod store;

fn epoch_ms(time: std::time::SystemTime) -> i64 {
    use std::time::UNIX_EPOCH;
    match time.duration_since(UNIX_EPOCH) {
        Ok(span) => i64::try_from(span.as_millis()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

#[cfg(test)]
mod fixture {
    use std::path::PathBuf;

    pub struct Home(pub PathBuf);

    impl Home {
        pub fn new() -> Self {
            let nonce = axio_core::crypto::base64url(&axio_core::crypto::random(12).unwrap());
            let path = std::env::temp_dir().join(format!("axio-dispatch-{nonce}"));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
}
