//! RFC 5322 SMTP Email Review Workflow Submission via `lettre` (`rustls-tls`).
//!
//! Traceability:
//! - FR-31 (Collaboration and Review Workflows: send PDF reviews via SMTP)
//! - FR-12.8 (`this.mailDoc()` transport foundation)

use anyhow::{anyhow, Result};
use lettre::message::{Attachment, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Message, SmtpTransport, Transport};

/// SMTP connection and sender settings for review submission (FR-31).
#[derive(Debug, Clone)]
pub struct ReviewEmailConfig {
    pub smtp_host: String,
    pub smtp_port: u16,
    pub username: String,
    pub password: String,
    pub from_address: String,
}

/// Builds an RFC 5322 email message with an optional PDF attachment (FR-31).
pub fn build_review_email_message(
    from: &str,
    to: &str,
    subject: &str,
    body_text: &str,
    pdf_attachment: Option<(&str, Vec<u8>)>,
) -> Result<Message> {
    let builder = Message::builder()
        .from(
            from.parse()
                .map_err(|e| anyhow!("Invalid sender email '{}': {}", from, e))?,
        )
        .to(to
            .parse()
            .map_err(|e| anyhow!("Invalid recipient email '{}': {}", to, e))?)
        .subject(subject);

    let msg = if let Some((filename, pdf_bytes)) = pdf_attachment {
        let content_type = "application/pdf"
            .parse()
            .map_err(|e| anyhow!("Invalid MIME type: {}", e))?;
        let attachment = Attachment::new(filename.to_string()).body(pdf_bytes, content_type);
        builder
            .multipart(
                MultiPart::mixed()
                    .singlepart(SinglePart::plain(body_text.to_string()))
                    .singlepart(attachment),
            )
            .map_err(|e| anyhow!("Failed to construct multipart review email: {}", e))?
    } else {
        builder
            .body(body_text.to_string())
            .map_err(|e| anyhow!("Failed to construct review email: {}", e))?
    };

    Ok(msg)
}

/// Submits a review email over SMTP using `rustls` TLS (`STARTTLS` / relay) (FR-31).
pub fn send_review_email(config: &ReviewEmailConfig, message: &Message) -> Result<()> {
    let creds = Credentials::new(config.username.clone(), config.password.clone());
    let mailer = SmtpTransport::relay(&config.smtp_host)
        .map_err(|e| anyhow!("Invalid SMTP relay '{}': {}", config.smtp_host, e))?
        .port(config.smtp_port)
        .credentials(creds)
        .build();
    mailer
        .send(message)
        .map_err(|e| anyhow!("SMTP review submission failed: {}", e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_build_review_email_message_with_pdf_attachment() {
        let msg = build_review_email_message(
            "author@ravpdf.test",
            "reviewer@ravpdf.test",
            "Please review draft",
            "Attached is the PDF for review.",
            Some(("draft.pdf", b"%PDF-1.7\n%%EOF\n".to_vec())),
        )
        .expect("build message");
        let raw = String::from_utf8_lossy(&msg.formatted()).into_owned();
        assert!(raw.contains("Please review draft"));
        assert!(raw.contains("application/pdf"));
        assert!(raw.contains("draft.pdf"));
    }
}
