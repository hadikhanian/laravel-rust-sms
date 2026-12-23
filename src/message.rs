//! What a caller asks a gateway to send.

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// A text message, with the line or sender it goes out from and an id that survives a retry.
///
/// The id is a time-ordered UUID. A gateway that accepts a request id sends it, so a queued
/// message that a worker retries reaches the recipient once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outgoing {
    id: String,
    text: String,
    from: Option<String>,
}

impl Outgoing {
    /// A message with this text and a fresh id.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            id: laravel::str::uuid7().to_string(),
            text: text.into(),
            from: None,
        }
    }

    /// Send from this line or sender name, in place of the gateway's default.
    pub fn from(mut self, from: impl Into<String>) -> Self {
        self.from = Some(from.into());
        self
    }

    /// The message's id, which a gateway uses as its request id.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The message's text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The line or sender the message asks for, if it named one.
    pub fn sender(&self) -> Option<&str> {
        self.from.as_deref()
    }

    /// Refuse a message a provider would reject anyway, before any request.
    pub fn check(&self) -> Result<()> {
        if self.text.trim().is_empty() {
            return Err(Error::Config("the message has no text".into()));
        }
        if self
            .from
            .as_deref()
            .is_some_and(|from| from.is_empty() || from.chars().any(char::is_control))
        {
            return Err(Error::Config(
                "the sender must be a line number or a sender name".into(),
            ));
        }

        Ok(())
    }
}

/// A provider template and the values that fill it.
///
/// Values keep the order they were added in, so a gateway that numbers its placeholders reads
/// them by position, and one that names them reads them by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Template {
    name: String,
    values: Vec<(String, String)>,
}

impl Template {
    /// A template with this provider-side name or id.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            values: Vec::new(),
        }
    }

    /// Fill one placeholder.
    pub fn value(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.values.push((name.into(), value.into()));
        self
    }

    /// The template's name or id.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The placeholders, in the order they were added.
    pub fn values(&self) -> &[(String, String)] {
        &self.values
    }

    /// The values only, in order, for a gateway that fills placeholders by position.
    pub fn ordered(&self) -> Vec<&str> {
        self.values
            .iter()
            .map(|(_, value)| value.as_str())
            .collect()
    }

    /// Refuse a template a provider would reject anyway, before any request.
    pub fn check(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            return Err(Error::Config("the template has no name".into()));
        }
        if self.values.iter().any(|(name, _)| name.trim().is_empty()) {
            return Err(Error::Config(
                "every template value needs a placeholder name".into(),
            ));
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_carries_an_id_of_its_own_through_a_retry() {
        let first = Outgoing::new("hello");
        let second = Outgoing::new("hello");

        assert_ne!(first.id(), second.id());
        assert_eq!(first.id().len(), 36);
        assert_eq!(
            serde_json::from_str::<Outgoing>(&serde_json::to_string(&first).unwrap()).unwrap(),
            first
        );
    }

    #[test]
    fn a_message_needs_text_and_a_clean_sender() {
        assert!(Outgoing::new("hello").check().is_ok());
        assert!(Outgoing::new("   ").check().is_err());
        assert!(
            Outgoing::new("hello")
                .from("30004505000017")
                .check()
                .is_ok()
        );
        assert!(Outgoing::new("hello").from("").check().is_err());
        assert!(Outgoing::new("hello").from("line\nbreak").check().is_err());
    }

    #[test]
    fn a_template_keeps_its_values_in_order_for_positional_gateways() {
        let template = Template::new("otp")
            .value("code", "482913")
            .value("minutes", "2");

        assert_eq!(template.name(), "otp");
        assert_eq!(template.ordered(), ["482913", "2"]);
        assert_eq!(template.values()[0].0, "code");
        assert!(template.check().is_ok());
        assert!(Template::new(" ").check().is_err());
        assert!(Template::new("otp").value("", "x").check().is_err());
        assert_eq!(
            serde_json::from_str::<Template>(&serde_json::to_string(&template).unwrap()).unwrap(),
            template
        );
    }
}
