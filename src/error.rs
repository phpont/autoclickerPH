use thiserror::Error;

#[derive(Error, Debug)]
pub enum ClickerError {
    #[error("failed to install mouse hook")]
    HookInstallFailed,

    #[error("failed to create enigo instance: {0}")]
    EnigoInit(String),

}

pub type Result<T> = std::result::Result<T, ClickerError>;
