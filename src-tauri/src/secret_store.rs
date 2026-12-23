//! 本机密钥/敏感 payload 的静态保护（阶段3加固）。
//!
//! Windows：使用 DPAPI（CryptProtectData/CryptUnprotectData，用户绑定 +
//! 应用 entropy）加密；密文以 `dpapi1:` 前缀 + base64 存入 SQLite payload。
//! 读取时识别前缀：无前缀视为旧版明文 payload，兼容读取并由调用方
//! 在启动时强制重写为密文（迁移自动完成）。
//! 非 Windows（仅开发环境，发布目标为 Windows）：透传明文并明确标注，
//! 但拒绝读取带 DPAPI 前缀的数据，避免静默误读。
//!
//! 注意：DPAPI 是用户绑定而非应用绑定——同一 Windows 用户下的进程
//! 仍可解密。它防的是离线拷走数据库文件/其他用户读取，不防本机
//! 同用户恶意进程；数据目录 ACL（见 ensure_app_data_acl）是另一层。

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use std::path::Path;

pub const PAYLOAD_PREFIX: &str = "dpapi1:";

/// DPAPI 可选 entropy：把密文绑定到本应用，别的程序即使同用户
/// 调用 CryptUnprotectData 也需知道此值。非密钥，仅作域分离。
#[cfg(windows)]
const DPAPI_ENTROPY: &[u8] = b"dualdesk-dpapi-v1";

/// 通用 DPAPI 加密。非 Windows 透传（仅开发环境）。
pub fn dpapi_protect(plain: &[u8]) -> Result<Vec<u8>, String> {
  #[cfg(windows)]
  {
    return dpapi_crypt(plain, true);
  }
  #[cfg(not(windows))]
  {
    return Ok(plain.to_vec());
  }
}

/// 通用 DPAPI 解密。非 Windows 透传（仅开发环境）。
pub fn dpapi_unprotect(cipher: &[u8]) -> Result<Vec<u8>, String> {
  #[cfg(windows)]
  {
    return dpapi_crypt(cipher, false);
  }
  #[cfg(not(windows))]
  {
    return Ok(cipher.to_vec());
  }
}

#[cfg(windows)]
fn dpapi_crypt(input: &[u8], protect: bool) -> Result<Vec<u8>, String> {
  use std::ffi::c_void;
  use windows::core::PCWSTR;
  use windows::Win32::Foundation::{LocalFree, HLOCAL};
  use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
  };

  if input.len() > u32::MAX as usize {
    return Err("待保护数据过大".to_string());
  }
  let in_blob = CRYPT_INTEGER_BLOB {
    cbData: input.len() as u32,
    pbData: input.as_ptr() as *mut u8,
  };
  let entropy_blob = CRYPT_INTEGER_BLOB {
    cbData: DPAPI_ENTROPY.len() as u32,
    pbData: DPAPI_ENTROPY.as_ptr() as *mut u8,
  };
  let mut out_blob = CRYPT_INTEGER_BLOB {
    cbData: 0,
    pbData: std::ptr::null_mut(),
  };
  // SAFETY: in_blob/entropy_blob 指向调用期间存活的切片；out_blob 由
  // DPAPI 分配（LocalAlloc），成功后复制出来并 LocalFree 释放。
  // CRYPTPROTECT_UI_FORBIDDEN 禁止任何 UI 提示，失败直接返回错误。
  let result = unsafe {
    if protect {
      CryptProtectData(
        &in_blob,
        PCWSTR::null(),
        Some(&entropy_blob),
        None,
        None,
        CRYPTPROTECT_UI_FORBIDDEN,
        &mut out_blob,
      )
    } else {
      CryptUnprotectData(
        &in_blob,
        None::<*mut windows::core::PWSTR>,
        Some(&entropy_blob),
        None::<*const c_void>,
        None,
        CRYPTPROTECT_UI_FORBIDDEN,
        &mut out_blob,
      )
    }
  };
  result.map_err(|e| {
    if protect {
      format!("DPAPI 加密失败：{e}")
    } else {
      format!("DPAPI 解密失败（数据可能属于其他 Windows 用户或已损坏）：{e}")
    }
  })?;
  if out_blob.pbData.is_null() {
    return Err("DPAPI 返回空结果".to_string());
  }
  // SAFETY: out_blob.pbData/cbData 由 DPAPI 成功填充，长度可信。
  let out = unsafe {
    std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize).to_vec()
  };
  // SAFETY: out_blob.pbData 为 LocalAlloc 分配，按文档用 LocalFree 释放。
  unsafe {
    let _ = LocalFree(Some(HLOCAL(out_blob.pbData as *mut c_void)));
  }
  Ok(out)
}

/// 把明文 JSON payload 编码为落盘形式。
/// Windows：`dpapi1:` + base64(DPAPI 密文)；加密失败返回 Err，
/// 调用方应中止保存，绝不静默回退明文落盘。
/// 非 Windows：透传明文（开发环境标注，发布版为 Windows）。
pub fn protect_payload(plain: &str) -> Result<String, String> {
  #[cfg(windows)]
  {
    let cipher = dpapi_protect(plain.as_bytes())?;
    return Ok(format!("{PAYLOAD_PREFIX}{}", B64.encode(cipher)));
  }
  #[cfg(not(windows))]
  {
    return Ok(plain.to_string());
  }
}

/// 解码落盘 payload，返回 (明文, 是否为 DPAPI 密文)。
/// 无前缀 = 旧版明文，兼容读取；Windows 上调用方应据此触发迁移重写。
pub fn unprotect_payload(stored: &str) -> Result<(String, bool), String> {
  let Some(encoded) = stored.strip_prefix(PAYLOAD_PREFIX) else {
    return Ok((stored.to_string(), false));
  };
  #[cfg(not(windows))]
  {
    let _ = encoded;
    return Err("该数据由 Windows DPAPI 加密，当前平台无法读取".to_string());
  }
  #[cfg(windows)]
  {
    let cipher = B64
      .decode(encoded.trim())
      .map_err(|_| "本地数据密文编码损坏".to_string())?;
    let plain = dpapi_unprotect(&cipher)?;
    let text =
      String::from_utf8(plain).map_err(|_| "本地数据解密后不是有效文本".to_string())?;
    return Ok((text, true));
  }
}

/// Windows 首次启动时把数据目录 ACL 收紧为仅当前用户（+ SYSTEM）。
/// 用 icacls 子进程实现；失败只记日志、不阻断启动。
/// 成功后写标记文件，后续启动跳过，避免反复改 ACL。
/// 非 Windows 为空操作。
pub fn ensure_app_data_acl(app_data_dir: &Path) {
  #[cfg(windows)]
  {
    let dir = app_data_dir.to_path_buf();
    std::thread::spawn(move || {
      let marker = dir.join(".acl_applied_v1");
      if marker.exists() {
        return;
      }
      let username = std::env::var("USERNAME").unwrap_or_default();
      if username.trim().is_empty() {
        crate::observability::log_event("WARN", "acl", "USERNAME 为空，跳过数据目录 ACL 收紧");
        return;
      }
      let domain = std::env::var("USERDOMAIN").unwrap_or_default();
      let principal = if domain.trim().is_empty() {
        username.clone()
      } else {
        format!("{domain}\\{username}")
      };
      // /inheritance:r 去掉继承的 ACE；/grant:r 仅给当前用户与 SYSTEM
      // 完全控制并向下继承到子文件/子目录。已有子项的继承 ACE 会随
      // 父目录 DACL 变更自动传播，无需 /T 递归（避免遍历 WebView
      // profile 的大量文件）。CREATE_NO_WINDOW 避免闪控制台窗口。
      use std::os::windows::process::CommandExt;
      const CREATE_NO_WINDOW: u32 = 0x0800_0000;
      let status = std::process::Command::new("icacls")
        .arg(&dir)
        .arg("/inheritance:r")
        .arg("/grant:r")
        .arg(format!("{principal}:(OI)(CI)F"))
        .arg("/grant:r")
        .arg("*S-1-5-18:(OI)(CI)F")
        .creation_flags(CREATE_NO_WINDOW)
        .status();
      match status {
        Ok(s) if s.success() => {
          let _ = std::fs::write(&marker, b"1");
          crate::observability::log_event("INFO", "acl", "数据目录 ACL 已收紧为仅当前用户");
        }
        Ok(s) => crate::observability::log_event(
          "WARN",
          "acl",
          &format!("数据目录 ACL 收紧失败（icacls 退出码 {:?}），不影响使用", s.code()),
        ),
        Err(e) => crate::observability::log_event(
          "WARN",
          "acl",
          &format!("数据目录 ACL 收紧失败：{e}，不影响使用"),
        ),
      }
    });
  }
  #[cfg(not(windows))]
  {
    let _ = app_data_dir;
  }
}
