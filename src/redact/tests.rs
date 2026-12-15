use super::Redactor;

fn redact(text: &str) -> String {
    Redactor::new(["known-value-123".to_owned(), "short".to_owned()]).redact(text)
}

#[test]
fn known_values_go_by_value_and_short_ones_stay() {
    assert_eq!(
        redact("a known-value-123b and short"),
        "a [redacted]b and short"
    );
}

#[test]
fn private_key_blocks_go_whole_and_other_blocks_stay() {
    let text = "x\n-----BEGIN RSA PRIVATE KEY-----\nMIIE\n-----END RSA PRIVATE KEY-----\ny\n\
                -----BEGIN CERTIFICATE-----\nMIIC\n-----END CERTIFICATE-----\n\
                -----BEGIN PRIVATE KEY-----\ncut off";
    assert_eq!(
        redact(text),
        "x\n[redacted private key]\ny\n-----BEGIN CERTIFICATE-----\nMIIC\n\
         -----END CERTIFICATE-----\n[redacted private key]"
    );
}

#[test]
fn key_and_token_shapes_go_and_ordinary_words_stay() {
    for secret in [
        "sk-proj-abcdefghijklmnopqrstuvwx1234",
        "sk-ant-api03-abcdefghijklmnop12345",
        "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
        "github_pat_11ABCDEFG0123456789_abcdefghijkl",
        "xoxb-123456789012-abcdefghijkl",
        "AKIAABCDEFGHIJKLMNOP",
    ] {
        assert_eq!(redact(&format!("({secret})")), "([redacted])", "{secret}");
    }
    for word in [
        "sk-learn-is-a-library-name",
        "task-1234",
        "sk-1",
        "AKIAlowercase0000000",
        "risk-assessment-2026-report",
    ] {
        assert_eq!(redact(word), word);
    }
}
