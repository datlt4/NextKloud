//! Auth primitives: argon2 hashing + HS256 JWT. Pure logic, fully unit-tested.
use argon2::{
    Argon2,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
};
use jsonwebtoken::{DecodingKey, EncodingKey, Header, Validation, decode, encode};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Claims {
    pub sub: Uuid, // user id
    pub adm: bool,
    pub exp: usize,
}

pub fn hash_password(password: &str) -> Result<String, String> {
    if password.len() < 8 {
        return Err("password must be at least 8 characters".into());
    }
    hash_password_unchecked(password)
}

/// Bypass policy — chỉ dùng khi seed admin mặc định (must_reset bắt đổi ngay).
pub fn hash_password_unchecked(password: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut rand::thread_rng());
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| e.to_string())
}

pub fn verify_password(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok()
}

pub fn create_jwt(user: Uuid, admin: bool, enc: &EncodingKey) -> Result<String, String> {
    let exp = (chrono::Utc::now() + chrono::Duration::days(7)).timestamp() as usize;
    encode(&Header::default(), &Claims { sub: user, adm: admin, exp }, enc)
        .map_err(|e| e.to_string())
}

pub fn verify_jwt(token: &str, dec: &DecodingKey) -> Result<Claims, String> {
    decode::<Claims>(token, dec, &Validation::default())
        .map(|d| d.claims)
        .map_err(|e| e.to_string())
}

/// Token tải 1 file, sống ngắn: đặt được vào URL `<a download>` mà không lộ JWT đăng nhập.
/// Không có trường `adm` nên không giải mã được thành `Claims` (không dùng làm token đăng nhập được).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DlClaims {
    pub sub: Uuid,
    pub path: String,
    pub exp: usize,
}

pub fn create_dl_token(user: Uuid, path: &str, enc: &EncodingKey) -> Result<String, String> {
    let exp = (chrono::Utc::now() + chrono::Duration::minutes(10)).timestamp() as usize;
    encode(&Header::default(), &DlClaims { sub: user, path: path.into(), exp }, enc).map_err(|e| e.to_string())
}

pub fn verify_dl_token(token: &str, dec: &DecodingKey) -> Result<DlClaims, String> {
    decode::<DlClaims>(token, dec, &Validation::default()).map(|d| d.claims).map_err(|e| e.to_string())
}

/// Vé xem site MkDocs (iframe không gửi được header): token nằm trong đường dẫn, sống 12 giờ, chỉ dùng cho /api/site.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiteClaims {
    pub sub: Uuid,
    pub root: String,
    pub site: bool,
    pub exp: usize,
}

pub fn create_site_token(owner: Uuid, root: &str, enc: &EncodingKey) -> Result<String, String> {
    let exp = (chrono::Utc::now() + chrono::Duration::hours(12)).timestamp() as usize;
    encode(&Header::default(), &SiteClaims { sub: owner, root: root.into(), site: true, exp }, enc).map_err(|e| e.to_string())
}

pub fn verify_site_token(token: &str, dec: &DecodingKey) -> Result<SiteClaims, String> {
    decode::<SiteClaims>(token, dec, &Validation::default()).map(|d| d.claims).map_err(|e| e.to_string())
}

/// Vé mở SSE (EventSource không gửi được header): sống 1 phút, không dùng thay login/download được.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvClaims {
    pub sub: Uuid,
    pub ev: bool,
    pub exp: usize,
}

pub fn create_ev_ticket(user: Uuid, enc: &EncodingKey) -> Result<String, String> {
    let exp = (chrono::Utc::now() + chrono::Duration::minutes(1)).timestamp() as usize;
    encode(&Header::default(), &EvClaims { sub: user, ev: true, exp }, enc).map_err(|e| e.to_string())
}

pub fn verify_ev_ticket(token: &str, dec: &DecodingKey) -> Result<Uuid, String> {
    decode::<EvClaims>(token, dec, &Validation::default()).map(|d| d.claims.sub).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dl_token_scoped() {
        let (enc, dec) = (EncodingKey::from_secret(b"s"), DecodingKey::from_secret(b"s"));
        let u = Uuid::new_v4();
        let t = create_dl_token(u, "a/b.bin", &enc).unwrap();
        let c = verify_dl_token(&t, &dec).unwrap();
        assert_eq!((c.sub, c.path.as_str()), (u, "a/b.bin"));
        assert!(verify_jwt(&t, &dec).is_err()); // không dùng làm token đăng nhập được
        let login = create_jwt(u, true, &enc).unwrap();
        assert!(verify_dl_token(&login, &dec).is_err());
        let ev = create_ev_ticket(u, &enc).unwrap();
        assert_eq!(verify_ev_ticket(&ev, &dec).unwrap(), u);
        assert!(verify_ev_ticket(&login, &dec).is_err() && verify_ev_ticket(&t, &dec).is_err());
        assert!(verify_jwt(&ev, &dec).is_err() && verify_dl_token(&ev, &dec).is_err());
    }

    #[test]
    fn hash_roundtrip_and_wrong_rejected() {
        let h = hash_password("correct-horse-1").unwrap();
        assert!(verify_password("correct-horse-1", &h));
        assert!(!verify_password("wrong-pass-2", &h));
        assert!(!verify_password("correct-horse-1", "not-a-hash"));
    }

    #[test]
    fn short_password_rejected() {
        assert!(hash_password("short1").is_err());
    }

    #[test]
    fn jwt_roundtrip() {
        let enc = EncodingKey::from_secret(b"test-secret-that-is-long-enough");
        let dec = DecodingKey::from_secret(b"test-secret-that-is-long-enough");
        let id = Uuid::new_v4();
        let tok = create_jwt(id, true, &enc).unwrap();
        let c = verify_jwt(&tok, &dec).unwrap();
        assert_eq!(c.sub, id);
        assert!(c.adm);
    }

    #[test]
    fn jwt_wrong_secret_rejected() {
        let enc = EncodingKey::from_secret(b"secret-a-long-enough-1");
        let dec = DecodingKey::from_secret(b"secret-b-long-enough-1");
        let tok = create_jwt(Uuid::new_v4(), false, &enc).unwrap();
        assert!(verify_jwt(&tok, &dec).is_err());
        assert!(verify_jwt("garbage.token.here", &dec).is_err());
    }

    #[test]
    fn jwt_expired_rejected() {
        let enc = EncodingKey::from_secret(b"secret-long-enough-x");
        let dec = DecodingKey::from_secret(b"secret-long-enough-x");
        let past = (chrono::Utc::now() - chrono::Duration::days(1)).timestamp() as usize;
        let tok = encode(
            &Header::default(),
            &Claims { sub: Uuid::new_v4(), adm: false, exp: past },
            &enc,
        )
        .unwrap();
        assert!(verify_jwt(&tok, &dec).is_err());
    }
}
