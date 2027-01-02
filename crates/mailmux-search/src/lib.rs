//! Gmail-style search for Mailmux.
//!
//! ```
//! use mailmux_search::{parse, build_where, highlight_terms};
//! let q = parse(r#"from:"Mario Rossi" -label:work fattura"#).unwrap();
//! let f = build_where(&q, 2); // $1 is reserved for the caller's user_id
//! let sql = format!("SELECT m.id FROM messages m WHERE m.user_id = $1 AND {}", f.sql);
//! assert_eq!(f.params.len(), 3);
//! assert_eq!(highlight_terms(&q), vec!["fattura".to_string()]);
//! # let _ = sql;
//! ```

mod ast;
mod lexer;
mod parser;
mod rename;
mod sql;

pub use ast::{
    widened,
    asks_notes, has_location_filter, highlight_terms, split_words, AgeUnit, Flag, Mailbox, Node, RelativeAge, Term,
};
pub use parser::{
    parse, parse_age, parse_date, parse_size, parse_with, DateOrder, ParseError, ParseOptions,
    MAX_DEPTH,
};
pub use rename::{rename_values, Renamed};
pub use sql::{build_where, escape_like, SqlFilter, SqlParam};

#[cfg(test)]
mod tests;
