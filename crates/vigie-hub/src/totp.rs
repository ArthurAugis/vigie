//! One-time codes (RFC 6238): SHA-1, 6 digits, 30 seconds.

use aws_lc_rs::hmac;
use sqlx::SqlitePool;
use subtle::ConstantTimeEq;

use crate::db;

/// Key in hexadecimal in `admin_config`.
pub const SETTING: &str = "totp_key";
const PERIOD: u64 = 30;

pub async fn key(db: &SqlitePool) -> sqlx::Result<Option<Vec<u8>>> {
    let Some(hex) = db::setting(db, SETTING).await? else {
        return Ok(None);
    };
    let key: Option<Vec<u8>> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect();
    // An unreadable key must block the login, not disable the protection.
    key.map(Some)
        .ok_or_else(|| sqlx::Error::Decode("unreadable TOTP key".into()))
}

pub fn generate_key() -> Result<Vec<u8>, getrandom::Error> {
    let mut key = vec![0; 20];
    getrandom::fill(&mut key)?;
    Ok(key)
}

pub fn hex(key: &[u8]) -> String {
    key.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn base32(key: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    key.chunks(5)
        .flat_map(|chunk| {
            let bits =
                chunk.iter().fold(0u64, |n, b| n << 8 | u64::from(*b)) << (8 * (5 - chunk.len()));
            (0..(chunk.len() * 8).div_ceil(5))
                .map(move |i| char::from(ALPHABET[(bits >> (35 - 5 * i) & 31) as usize]))
        })
        .collect()
}

pub fn uri(secret: &str, user: &str) -> String {
    let user: String = url::form_urlencoded::byte_serialize(user.as_bytes()).collect();
    format!(
        "otpauth://totp/Vigie:{}?secret={secret}&issuer=Vigie",
        user.replace('+', "%20")
    )
}

/// Period matching `code`, with a tolerance of one period on each side.
pub fn matching_step(key: &[u8], code: &str, now: i64) -> Option<u64> {
    let code: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    let step = u64::try_from(now).ok()? / PERIOD;
    (step.saturating_sub(1)..=step + 1)
        .find(|step| bool::from(code_at(key, *step).as_bytes().ct_eq(code.as_bytes())))
}

fn code_at(key: &[u8], step: u64) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, key);
    let tag = hmac::sign(&key, &step.to_be_bytes());
    let digest = tag.as_ref();
    let offset = digest.last().map_or(0, |b| usize::from(b & 15));
    let value = digest[offset..offset + 4]
        .iter()
        .fold(0u32, |n, b| n << 8 | u32::from(*b));
    format!("{:06}", (value & 0x7fff_ffff) % 1_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc_6238_vectors() {
        let key = b"12345678901234567890";
        for (time, code) in [
            (59, "287082"),
            (1_111_111_109, "081804"),
            (20_000_000_000, "353130"),
        ] {
            assert_eq!(matching_step(key, code, time), Some(time as u64 / 30));
        }
        assert!(
            matching_step(key, "287 082", 59 + 30).is_some(),
            "previous period"
        );
        assert_eq!(matching_step(key, "287082", 59 + 90), None);
        assert_eq!(matching_step(key, "", 59), None);
    }

    #[test]
    fn base32_rfc_4648() {
        assert_eq!(base32(b"foobar"), "MZXW6YTBOI");
        assert_eq!(
            base32(b"12345678901234567890"),
            "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"
        );
    }
}
