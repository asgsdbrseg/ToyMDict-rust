//! Sort key generation for dictionary entries.
//!
//! This module provides functions to generate sort keys for different character encodings
//! (UTF-8, UTF-16LE, GBK, Big5). Sort keys are used for fast and accurate string comparison
//! in dictionary lookups.
//!
//! # Examples
//!
//! ```
//! use mdx::sort_key::get_sort_key;
//! use mdx::meta_unit::MetaUnit;
//!
//! // Get sort key for a string
//! let sort_key = get_sort_key("hello", false, false, "utf-8").unwrap();
//! assert!(!sort_key.is_empty());
//! ```

use std::io::Cursor;

use byteorder::{LittleEndian, BigEndian, ReadBytesExt, WriteBytesExt};

use crate::utils::icu_wrapper::UChar;
use crate::storage::meta_unit::{MetaUnit, ZdbVersion};
use crate::{Result, ZdbError};

/// Checks if two bytes form a valid Big5 character.
pub fn is_big5(c1: u8, c2: u8) -> bool {
    return (c1 >= 0xa1) && (c1 <= 0xf9) 
            && ((c2 >= 0x40) && (c2 <= 0x7e) || (c2 >= 0xa1) && (c2 <= 0xfe));
}

/// Checks if two bytes form a valid GBK character.
pub fn is_gbk(c1: u8, c2: u8) -> bool {
    let ch = c1 as u16 * 256 + c2 as u16;
    return (ch > 0x8140 && ch < 0xfefe) && c2 != 0xff;
}


/// Generates a sort key for a multi-byte encoded string.
///
/// # Arguments
///
/// * `mb_str` - The multi-byte encoded string
/// * `fold_case` - Whether to convert to lowercase
/// * `alpha_and_digit_only` - Whether to keep only alphanumeric characters
/// * `encoding_label` - Character encoding label (e.g., "gbk", "big5", "utf-8")
///
/// # Returns
///
/// Returns the sort key as a byte vector.
pub fn mb_get_sort_key( mb_str: &[u8], fold_case: bool, alpha_and_digit_only: bool, encoding_label: &str) -> Result<Vec<u8>> {
    let mut folded_key = Vec::new();
    let is_gbk_encoding = encoding_label.to_lowercase()=="gbk";
    let is_big5_encoding = encoding_label.to_lowercase()=="big5";

    for i in 0..mb_str.len() {
        let mut ch = mb_str[i];
        if i < mb_str.len() - 1 {
            let nextch = mb_str[i + 1];
            if (is_big5_encoding && is_big5(ch, nextch)) || (is_gbk_encoding &&is_gbk(ch, nextch)) 
            {
                folded_key.push(ch);
                folded_key.push(nextch);
                continue;
            }
        }
        if fold_case {
            if (ch >= b'A') && (ch <= b'Z') {
                ch = ch - b'A' + b'a';
                folded_key.push(ch);
                continue;
            }
        }
        if alpha_and_digit_only {
            if ch.is_ascii_alphabetic() || ch.is_ascii_digit() || ch > 127 {
                folded_key.push(ch);
            }
        }else{
            folded_key.push(ch);
        }
    }
    return Ok(folded_key);
}

/// Generates a sort key for a wide character (UTF-16LE) string.
///
/// # Arguments
///
/// * `wc_str` - The wide character string (UTF-16LE encoded)
/// * `fold_case` - Whether to convert to lowercase
/// * `alpha_and_digit_only` - Whether to keep only alphanumeric characters
///
/// # Returns
///
/// Returns the sort key as a byte vector.
pub fn wc_get_sort_key( wc_str: &[u8], fold_case: bool, alpha_and_digit_only: bool) -> Result<Vec<u8>> {
    if wc_str.len()%2!=0 {
        return Err(ZdbError::invalid_data_format("Wide char string length must be even"));
    }
    let mut folded_key = Vec::with_capacity(wc_str.len());
    let mut cursor_in = Cursor::new(wc_str);
    let mut cursor_out = Cursor::new(&mut folded_key);
    for _ in 0..wc_str.len()/2 {
        let wc = cursor_in.read_u16::<LittleEndian>()?;
        if wc<=0xff {
            let mut ch = wc as u8;
            if fold_case {
                if (ch >= b'A') && (ch <= b'Z') {
                    ch = ch - b'A' + b'a';
                    cursor_out.write_u16::<BigEndian>(ch as u16)?;
                    continue;
                }
            }
            if alpha_and_digit_only {
                if ch.is_ascii_alphabetic() || ch.is_ascii_digit() || ch > 127 {
                    cursor_out.write_u16::<BigEndian>(ch as u16)?;
                }
            }else{
                cursor_out.write_u16::<BigEndian>(ch as u16)?;
            }
        }else {
            cursor_out.write_u16::<BigEndian>(wc)?;
        }
    }
    return Ok(folded_key);
}

pub fn get_sort_key(key: &[u8], meta_info: &MetaUnit) -> Result<Vec<u8>> {
    if meta_info.version==ZdbVersion::V3{
        let key_uchar = UChar::try_from(String::from_utf8_lossy(key).into_owned().as_str())?;
        Ok(meta_info.collator.get_sort_key(&key_uchar))
    }else{
        let fold_case = !meta_info.db_info.key_case_sensitive || meta_info.db_info.is_mdd;
        let alpha_and_digit_only = meta_info.db_info.strip_key && !meta_info.db_info.is_mdd;
        if meta_info.db_info.is_utf16 {
                wc_get_sort_key(key, fold_case, alpha_and_digit_only)
        } else {
                mb_get_sort_key(key, fold_case, alpha_and_digit_only, &meta_info.db_info.encoding_label)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 回归：wc_get_sort_key 必须以 BigEndian 写 u16 码元，使 sort key 的
    /// 字节序比较等价于 UTF-16 码点序比较。此前用 NativeEndian（x86=LE），
    /// 跨字节边界（如 0x8CFF→0x8D00）时低字节进位会颠倒大小关系，导致
    /// V2 词典 sort key 出现逆序对、二分静默落空（@@@LINK 目标找不到）。
    fn utf16le(cps: &[u16]) -> Vec<u8> {
        let mut v = Vec::with_capacity(cps.len() * 2);
        for &cp in cps {
            v.extend_from_slice(&cp.to_le_bytes());
        }
        v
    }

    #[test]
    fn sort_key用大端且码元序单调() {
        // 单个码元应为大端：0x1234 -> [0x12, 0x34]
        let one = wc_get_sort_key(&utf16le(&[0x1234]), false, false).unwrap();
        assert_eq!(one, vec![0x12, 0x34], "sort key 必须按 BigEndian 写出");

        // 跨字节边界的连续码元序列，sort key 必须单调递增（无逆序对）
        let cps: Vec<u16> = (0x8c00u16..=0x8d00u16).collect();
        let mut prev: Option<Vec<u8>> = None;
        for cp in cps {
            let sk = wc_get_sort_key(&utf16le(&[cp]), true, false).unwrap();
            if let Some(p) = &prev {
                assert!(p <= &sk, "码元 U+{:04X} 的 sort key 发生逆序", cp);
            }
            prev = Some(sk);
        }
    }

    #[test]
    fn sort_key大小写折叠在大端下仍单调() {
        // fold_case=true 时 A(0x41) 折为 a(0x61)，仍保持大端且有序
        let upper = wc_get_sort_key(&utf16le(&[0x41]), true, false).unwrap();
        let lower = wc_get_sort_key(&utf16le(&[0x61]), true, false).unwrap();
        assert_eq!(upper, vec![0x00, 0x61]);
        assert_eq!(upper, lower);
    }
}