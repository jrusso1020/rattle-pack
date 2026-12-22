use super::*;
use std::cell::RefCell;
use std::rc::Rc;

pub(super) type Label = &'static str;
#[derive(Default, Clone)]
pub(super) struct Trace {
    pub(super) log: Rc<RefCell<Vec<Label>>>,
    pub(super) fail: Option<Label>,
}

impl Trace {
    pub(super) fn event(&self, label: Label) -> Result<(), Label> {
        self.log.borrow_mut().push(label);
        if self.fail == Some(label) {
            return Err(label);
        }
        Ok(())
    }

    pub(super) fn events(&self) -> Vec<Label> {
        self.log.borrow().clone()
    }
}

impl Database for Trace {
    type Error = Label;
    type Tx = Self;
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }
    fn select(&self, _: &str, _: &[&[u8]], _: usize) -> Result<RawRows, Label> {
        panic!("unexpected read outside transaction")
    }
    fn begin(&self) -> Result<Self, Label> {
        self.event("begin")?;
        Ok(self.clone())
    }
}

impl TransactionIsolation for Trace {
    type Level = Label;
    fn begin_at(&self, level: Label) -> Result<Self, Label> {
        self.event(level)?;
        Ok(self.clone())
    }
}

impl Session for Trace {
    type Error = Label;
    fn dialect(&self) -> Dialect {
        Dialect::Postgres
    }
    fn query(&mut self, _: &'static str, _: &[&[u8]], _: usize) -> Result<RawRows, Label> {
        panic!("unexpected query")
    }
    fn select(&mut self, _: &str, _: &[&[u8]], _: usize) -> Result<RawRows, Label> {
        panic!("unexpected read")
    }
    fn commit(self) -> Result<(), Label> {
        self.event("commit")
    }
    fn rollback(self) -> Result<(), Label> {
        self.event("rollback")
    }
}

impl SandboxSession for Trace {
    fn check_constraints(&mut self) -> Result<(), Label> {
        self.event("check")
    }
}
