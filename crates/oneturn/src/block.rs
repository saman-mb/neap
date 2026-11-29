/// One volatile context block. The packer trims these from the end under
/// budget pressure. Nothing on a block is part of the stable prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub text: String,
}

impl Block {
    pub fn new(text: impl Into<String>) -> Self {
        Self { text: text.into() }
    }
}
