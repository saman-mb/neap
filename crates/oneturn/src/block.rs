#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetClass {
    Pinned,
    Droppable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub text: String,
    pub class: BudgetClass,
}

impl Block {
    pub fn pinned(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            class: BudgetClass::Pinned,
        }
    }

    pub fn droppable(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            class: BudgetClass::Droppable,
        }
    }
}
