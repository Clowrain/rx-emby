use crate::auth::XiaoyaError;
use std::time::{SystemTime, UNIX_EPOCH};

const TOTP_STEP_SECS: u64 = 30;
const TOTP_MODULO: u32 = 1_000_000;
const SHA1_BLOCK_SIZE: usize = 64;

/// 基于 Base32 密钥计算当前 30 秒时间步的 6 位 RFC 6238 TOTP（HMAC-SHA1）验证码。
pub(crate) fn generate_totp_code(secret: &str) -> Result<String, XiaoyaError> {
    let key = decode_base32(secret)?;
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| XiaoyaError::Message("系统时间早于 Unix 纪元，无法计算 TOTP".to_string()))?
        .as_secs();
    let counter = (now_secs / TOTP_STEP_SECS).to_be_bytes();
    let digest = hmac_sha1(&key, &counter);
    let offset = (digest[19] & 0x0f) as usize;
    let binary = (u32::from(digest[offset] & 0x7f) << 24)
        | (u32::from(digest[offset + 1]) << 16)
        | (u32::from(digest[offset + 2]) << 8)
        | u32::from(digest[offset + 3]);
    Ok(format!("{:06}", binary % TOTP_MODULO))
}

fn decode_base32(input: &str) -> Result<Vec<u8>, XiaoyaError> {
    let cleaned: String = input
        .chars()
        .filter(|ch| !ch.is_ascii_whitespace() && *ch != '-')
        .collect();
    let trimmed = cleaned.trim_end_matches('=');
    if trimmed.is_empty() {
        return Err(XiaoyaError::Message("AList OTP 密钥不能为空".to_string()));
    }

    let mut out = Vec::with_capacity(trimmed.len() * 5 / 8);
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    for byte in trimmed.bytes() {
        let val = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a',
            b'2'..=b'7' => byte - b'2' + 26,
            _ => {
                return Err(XiaoyaError::Message(
                    "AList OTP 密钥包含无效 Base32 字符".to_string(),
                ));
            }
        };
        buffer = (buffer << 5) | u32::from(val);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    if out.is_empty() {
        return Err(XiaoyaError::Message(
            "AList OTP 密钥长度不足，无法解码".to_string(),
        ));
    }
    Ok(out)
}

fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; 20] {
    let mut block_key = [0u8; SHA1_BLOCK_SIZE];
    if key.len() > SHA1_BLOCK_SIZE {
        block_key[..20].copy_from_slice(&sha1(key));
    } else {
        block_key[..key.len()].copy_from_slice(key);
    }

    let mut inner = Vec::with_capacity(SHA1_BLOCK_SIZE + message.len());
    for byte in block_key {
        inner.push(byte ^ 0x36);
    }
    inner.extend_from_slice(message);
    let inner_hash = sha1(&inner);

    let mut outer = [0u8; SHA1_BLOCK_SIZE + 20];
    for (idx, byte) in block_key.into_iter().enumerate() {
        outer[idx] = byte ^ 0x5c;
    }
    outer[SHA1_BLOCK_SIZE..].copy_from_slice(&inner_hash);
    sha1(&outer)
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % SHA1_BLOCK_SIZE != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut state: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    for chunk in padded.as_chunks::<SHA1_BLOCK_SIZE>().0 {
        compress_sha1_block(&mut state, chunk);
    }

    let mut out = [0u8; 20];
    for (idx, word) in state.into_iter().enumerate() {
        out[idx * 4..(idx + 1) * 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn compress_sha1_block(state: &mut [u32; 5], chunk: &[u8]) {
    let mut words = [0u32; 80];
    for (idx, word) in words.iter_mut().take(16).enumerate() {
        let base = idx * 4;
        *word = u32::from_be_bytes([
            chunk[base],
            chunk[base + 1],
            chunk[base + 2],
            chunk[base + 3],
        ]);
    }
    for idx in 16..80 {
        words[idx] =
            (words[idx - 3] ^ words[idx - 8] ^ words[idx - 14] ^ words[idx - 16]).rotate_left(1);
    }

    let [mut a, mut b, mut c, mut d, mut e] = *state;
    for (idx, &word) in words.iter().enumerate() {
        let (f, k) = match idx {
            0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999),
            20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
            40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
            _ => (b ^ c ^ d, 0xCA62_C1D6),
        };
        let temp = a
            .rotate_left(5)
            .wrapping_add(f)
            .wrapping_add(e)
            .wrapping_add(k)
            .wrapping_add(word);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = temp;
    }

    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
}
