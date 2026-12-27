#[derive(Debug,PartialEq,Eq)]
pub enum Error{Configuration,Connect,Statement,Bindings,Execute,Result,Unusable,Unsupported}
