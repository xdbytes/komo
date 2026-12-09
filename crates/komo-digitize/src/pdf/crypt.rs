//! 标准安全处理器的解密（ISO 32000-1 第 7.6 节），只做用户密码为空的文件：普通阅读器不问密码就能
//! 打开的那种。富士的手册多是这样加密的：C200（AES-128，V4 R4）、Provia 100F 和 Astia 100F
//! （RC4 40 位）。权限位（`P`）不管，读不读数由项目所有者定（决定记录 D-39 补充）。
//!
//! - 文件密钥：算法 2（第 7.6.3.3 节），空密码补成 32 字节的填充串；
//! - 核对：按算法 4（R2）、算法 5（R3、R4）算出 `U`，和文件里的比；对不上就是要密码，报错；
//! - 每个对象的密钥：算法 1（第 7.6.2 节），文件密钥接上对象号、代号做 MD5，AES 再接 `sAlT`；
//! - RC4（V1、V2，V4 里的 `/V2`）和 AES-128-CBC（V4 里的 `/AESV2`：前 16 字节是 IV，PKCS#5 填充）。
//!
//! 不解密的：交叉引用流、加密字典本身，V4 里 `EncryptMetadata` 为假时的元数据流（第 7.6.1 节）；
//! 对象流里的对象跟着对象流一起解，不再单独解（第 7.5.7 节）。

use std::collections::BTreeMap;

use aes::Aes128;
use aes::cipher::{BlockDecrypt, KeyInit, generic_array::GenericArray};
use anyhow::{Result, bail};
use md5::{Digest, Md5};

use super::{Dict, Object};

/// 算法 2 第 a 步的填充串（空密码就是它本身）。
const PADDING: [u8; 32] = [
    0x28, 0xbf, 0x4e, 0x5e, 0x4e, 0x75, 0x8a, 0x41, 0x64, 0x00, 0x4e, 0x56, 0xff, 0xfa, 0x01, 0x08,
    0x2e, 0x2e, 0x00, 0xb6, 0xd0, 0x68, 0x3e, 0x80, 0x2f, 0x0c, 0xa9, 0xfe, 0x64, 0x53, 0x69, 0x7a,
];

/// 一类数据（字符串、流）用的加密方法。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// 不加密（V4 的 `/Identity`、`/CFM /None`）。
    Identity,
    Rc4,
    Aes128,
}

/// 从加密字典里读出的参数。
#[derive(Clone, Debug)]
pub struct Decryptor {
    /// 文件密钥（5–16 字节）。
    key: Vec<u8>,
    strings: Method,
    streams: Method,
    /// V4 的命名加密过滤器（`/CF`），流的 `/Crypt` 过滤器指名时用。
    filters: BTreeMap<String, Method>,
    /// 元数据流是否加密（V4 的 `EncryptMetadata`，缺省为真）。
    pub encrypt_metadata: bool,
}

/// 加密字典的项：`get` 解开间接引用。
pub trait Lookup {
    fn lookup<'a>(&'a self, dict: &'a Dict, key: &str) -> Option<&'a Object>;
}

impl Decryptor {
    /// 按加密字典和文件标识（`ID` 的第一个字符串）建好；空密码打不开时报错。
    pub fn new(lookup: &impl Lookup, encrypt: &Dict, id0: &[u8]) -> Result<Self> {
        let int = |key: &str| lookup.lookup(encrypt, key).and_then(Object::as_i64);
        let bytes = |key: &str| match lookup.lookup(encrypt, key) {
            Some(Object::Str(s)) => Some(s.clone()),
            _ => None,
        };
        match lookup.lookup(encrypt, "Filter").and_then(Object::as_name) {
            Some("Standard") => {}
            other => bail!("加密的安全处理器是 {other:?}，只支持 Standard"),
        }
        let version = int("V").unwrap_or(0);
        let revision = int("R").unwrap_or(0);
        if !(2..=4).contains(&revision) {
            bail!("加密的版本 R{revision} 不支持（只支持 R2–R4：RC4、AES-128）");
        }
        let encrypt_metadata = !matches!(
            lookup.lookup(encrypt, "EncryptMetadata"),
            Some(Object::Bool(false))
        );
        let mut filters = BTreeMap::new();
        let (length, strings, streams) = match version {
            1 => (5, Method::Rc4, Method::Rc4),
            2 | 3 => (
                key_bytes(int("Length").unwrap_or(40)),
                Method::Rc4,
                Method::Rc4,
            ),
            4 => {
                if let Some(cf) = lookup.lookup(encrypt, "CF").and_then(Object::as_dict) {
                    for (name, filter) in cf {
                        let Some(filter) = filter.as_dict() else {
                            continue;
                        };
                        let method = match lookup.lookup(filter, "CFM").and_then(Object::as_name) {
                            None | Some("None") => Method::Identity,
                            Some("V2") => Method::Rc4,
                            Some("AESV2") => Method::Aes128,
                            Some(other) => bail!("加密过滤器 {name} 的方法 {other} 不支持"),
                        };
                        filters.insert(name.clone(), method);
                    }
                }
                let named = |key: &str| -> Result<Method> {
                    match lookup.lookup(encrypt, key).and_then(Object::as_name) {
                        None | Some("Identity") => Ok(Method::Identity),
                        Some(name) => filters.get(name).copied().ok_or_else(|| {
                            anyhow::anyhow!("{key} 指的加密过滤器 {name} 不在 CF 里")
                        }),
                    }
                };
                // V4 的密钥都是 128 位（AESV2 必须是；Acrobat 写的 RC4 也是）。
                (16, named("StrF")?, named("StmF")?)
            }
            other => bail!("加密的算法 V{other} 不支持（只支持 V1、V2、V4）"),
        };
        let (Some(owner), Some(user), Some(permissions)) = (bytes("O"), bytes("U"), int("P"))
        else {
            bail!("加密字典缺 O、U 或 P");
        };
        if owner.len() < 32 || user.len() < 16 {
            bail!("加密字典的 O、U 太短");
        }
        let key = file_key(&owner, permissions, id0, revision, length, encrypt_metadata);
        let expected = user_entry(&key, revision, id0);
        let compare = if revision == 2 { 32 } else { 16 };
        if user.len() < compare || user[..compare] != expected[..compare] {
            bail!("这份 PDF 要用户密码才能打开（空密码对不上 U）");
        }
        Ok(Self {
            key,
            strings,
            streams,
            filters,
            encrypt_metadata,
        })
    }

    pub fn strings(&self) -> Method {
        self.strings
    }

    pub fn streams(&self) -> Method {
        self.streams
    }

    /// 流的 `/Crypt` 过滤器指名的加密过滤器（第 7.4.10 节）；`Identity` 或没写名字是不加密。
    pub fn named(&self, name: Option<&str>) -> Method {
        match name {
            None | Some("Identity") => Method::Identity,
            Some(name) => self.filters.get(name).copied().unwrap_or(Method::Identity),
        }
    }

    /// 解开对象 `number`（代号 `generation`）里的一段数据。
    pub fn decrypt(&self, method: Method, number: u32, generation: u16, data: &[u8]) -> Vec<u8> {
        match method {
            Method::Identity => data.to_vec(),
            Method::Rc4 => rc4(&object_key(&self.key, number, generation, false), data),
            Method::Aes128 => aes_cbc(&object_key(&self.key, number, generation, true), data),
        }
    }
}

/// 算法 1：对象的密钥。
pub(crate) fn object_key(key: &[u8], number: u32, generation: u16, aes: bool) -> Vec<u8> {
    let mut md5 = Md5::new();
    md5.update(key);
    md5.update(&number.to_le_bytes()[..3]);
    md5.update(generation.to_le_bytes());
    if aes {
        md5.update(b"sAlT");
    }
    let n = (key.len() + 5).min(16);
    md5.finalize()[..n].to_vec()
}

/// `Length` 写的是位数（40–128）；有的文件写成字节数（5–16）。
fn key_bytes(length: i64) -> usize {
    let bytes = if length <= 16 { length } else { length / 8 };
    bytes.clamp(5, 16) as usize
}

/// 算法 2：空密码的文件密钥。
pub(crate) fn file_key(
    owner: &[u8],
    permissions: i64,
    id0: &[u8],
    revision: i64,
    length: usize,
    encrypt_metadata: bool,
) -> Vec<u8> {
    let mut md5 = Md5::new();
    md5.update(PADDING);
    md5.update(&owner[..32]);
    // P 是 32 位有符号整数，按无符号的低位在前。
    md5.update((permissions as i32 as u32).to_le_bytes());
    md5.update(id0);
    if revision >= 4 && !encrypt_metadata {
        md5.update([0xff; 4]);
    }
    let mut hash = md5.finalize().to_vec();
    if revision >= 3 {
        for _ in 0..50 {
            hash = Md5::digest(&hash[..length]).to_vec();
        }
    }
    hash.truncate(length);
    hash
}

/// 算法 4（R2）、算法 5（R3、R4）：空密码时 `U` 应有的值（R3 起只比前 16 字节）。
pub(crate) fn user_entry(key: &[u8], revision: i64, id0: &[u8]) -> Vec<u8> {
    if revision == 2 {
        return rc4(key, &PADDING);
    }
    let mut md5 = Md5::new();
    md5.update(PADDING);
    md5.update(id0);
    let mut value = rc4(key, &md5.finalize());
    for i in 1..=19u8 {
        let round: Vec<u8> = key.iter().map(|b| b ^ i).collect();
        value = rc4(&round, &value);
    }
    value.resize(32, 0);
    value
}

/// RC4（加密、解密是同一个运算）。
pub(crate) fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut state: [u8; 256] = std::array::from_fn(|i| i as u8);
    let mut j = 0u8;
    for i in 0..256 {
        j = j.wrapping_add(state[i]).wrapping_add(key[i % key.len()]);
        state.swap(i, usize::from(j));
    }
    let (mut i, mut j) = (0u8, 0u8);
    data.iter()
        .map(|&byte| {
            i = i.wrapping_add(1);
            j = j.wrapping_add(state[usize::from(i)]);
            state.swap(usize::from(i), usize::from(j));
            let k = state[usize::from(state[usize::from(i)].wrapping_add(state[usize::from(j)]))];
            byte ^ k
        })
        .collect()
}

/// AES-128-CBC 解密：前 16 字节是 IV，去掉 PKCS#5 填充。不满一块的尾巴丢掉，填充不对的保留原样
/// （和 FlateDecode 一样宽容：有的文件写得不规范）。
pub(crate) fn aes_cbc(key: &[u8], data: &[u8]) -> Vec<u8> {
    if data.len() < 16 {
        return Vec::new();
    }
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let (iv, body) = data.split_at(16);
    let mut previous: &[u8] = iv;
    let mut out = Vec::with_capacity(body.len());
    for chunk in body.as_chunks::<16>().0 {
        let mut block = GenericArray::clone_from_slice(chunk);
        cipher.decrypt_block(&mut block);
        out.extend(block.iter().zip(previous).map(|(a, b)| a ^ b));
        previous = chunk;
    }
    if let Some(&pad) = out.last() {
        let pad = usize::from(pad);
        if (1..=16).contains(&pad)
            && out.len() >= pad
            && out[out.len() - pad..]
                .iter()
                .all(|&b| usize::from(b) == pad)
        {
            out.truncate(out.len() - pad);
        }
    }
    out
}

/// 把对象里的字符串都解开（字典、数组里的也算）。
pub fn decrypt_strings(object: &mut Object, decrypt: &impl Fn(&[u8]) -> Vec<u8>) {
    match object {
        Object::Str(bytes) => *bytes = decrypt(bytes),
        Object::Array(items) => {
            for item in items {
                decrypt_strings(item, decrypt);
            }
        }
        Object::Dict(dict) => {
            for value in dict.values_mut() {
                decrypt_strings(value, decrypt);
            }
        }
        _ => {}
    }
}
