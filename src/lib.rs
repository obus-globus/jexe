pub mod cache;
pub mod classify;
pub mod command;
pub mod identity;

#[derive(Clone, Copy)]
pub struct Embedded {
    pub name: &'static str,
    pub hash: [u8; 32],
    pub bytes: &'static [u8],
}

include!(concat!(env!("OUT_DIR"), "/embedded.rs"));
