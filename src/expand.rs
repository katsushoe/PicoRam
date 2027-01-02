use crate::{
    aim::{self, Memory, Result},
    aim_query,
    profile::Profile,
    startup,
};
use std::{
    env,
    process::Stdio,
    thread,
    time::{Duration, Instant},
};

const MIB: u64 = 1 << 20;
const CHANGED: &str = "対象の RAM ディスクを確認できません。「更新」で確認してください。";
const UNKNOWN: &str = "拡張結果を確認できません。解除せず「更新」で容量を確認してください。";
pub fn target(input: &str) -> Result<u64> {
    input
        .parse::<u64>()
        .ok()
        .filter(|n| (64..2_097_152).contains(n) && input.bytes().all(|b| b.is_ascii_digit()))
        .map(|n| n * MIB)
        .ok_or_else(|| "拡張後の合計容量を 64～2097151 MiB で指定してください。".into())
}
fn check(current: u64, requested: u64, free: u64) -> Result<()> {
    if current < 64 * MIB || current % MIB != 0 {
        return Err(CHANGED.into());
    }
    if requested < current {
        return Err(format!(
            "縮小はできません。現在の {} MiB より大きい容量を指定してください。",
            current / MIB
        ));
    }
    // AIM は拡張後の全領域を確保してから既存のデータを移す。
    if requested > current && requested / MIB > free.saturating_sub(512) {
        return Err(format!(
            "拡張には合計容量に加えて 512 MiB の空きが必要です（現在 {free} MiB）。"
        ));
    }
    Ok(())
}
fn execute(d: &str, id: &[u16], number: u32, current: u64, requested: u64) -> Result<()> {
    let exe = env::current_exe().map_err(|_| CHANGED)?;
    let mut child = startup::powershell(include_str!("expand.ps1"), CHANGED)?
        .env("PICORAM_LETTER", &d[..1])
        .env(
            "PICORAM_VOLUME",
            String::from_utf16_lossy(id).trim_end_matches('\0'),
        )
        .env("PICORAM_AIM", exe.with_file_name("aim_ll.exe"))
        .env("PICORAM_NUMBER", format!("{number:06X}"))
        .env("PICORAM_CURRENT", current.to_string())
        .env("PICORAM_TARGET", requested.to_string())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|_| "拡張処理を開始できません。")?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return outcome(status.code()),
            Ok(None) if start.elapsed() < Duration::from_secs(180) => {
                thread::sleep(Duration::from_millis(100))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(UNKNOWN.into());
            }
        }
    }
}

fn outcome(code: Option<i32>) -> Result<()> {
    match code {
        Some(0) => Ok(()),
        Some(10) => Err(CHANGED.into()),
        Some(11) => Err("現在と同じ容量です。より大きい容量を指定してください。".into()),
        Some(12) => Err("別の拡張処理が進行中です。完了後に更新してください。".into()),
        Some(13) => Err(
            "NTFS の拡張を確認できません。解除せず、同じ合計容量で「拡張」を再試行してください。"
                .into(),
        ),
        _ => Err(UNKNOWN.into()),
    }
}

pub fn run(d: &str, id: &[u16], input: &str, sync: bool) -> Result<String> {
    aim::letter(d)?;
    let requested = target(input)?;
    let size = (requested / MIB).to_string();
    let plan = sync
        .then(|| startup::Resize::prepare(d, &size))
        .transpose()?;
    let status = aim::inspect(d)?;
    if !status.expandable || status.id.as_deref() != Some(id) {
        return Err(CHANGED.into());
    }
    let Some((Memory::Virtual, number, current)) = aim_query::device(id) else {
        return Err(CHANGED.into());
    };
    check(current, requested, aim::free_memory()?)?;
    execute(d, id, number, current, requested)?;
    if aim::inspect(d)?.id.as_deref() != Some(id)
        || aim_query::device(id) != Some((Memory::Virtual, number, requested))
    {
        return Err(UNKNOWN.into());
    }
    let mut text = format!("{d} を {size} MiB に拡張しました。");
    let saved = Profile {
        drive: d.into(),
        size,
        fs: "NTFS".into(),
        kind: Memory::Virtual,
        large: false,
    }
    .save();
    if let Some(plan) = plan {
        if plan.commit().is_err() {
            return Err(format!(
                "{text}\r\n自動作成の容量は「自動起動設定…」で確認してください。"
            ));
        }
        text.push_str("\r\n自動作成の容量も更新しました。");
    }
    if !saved {
        return Err(format!("{text}\r\n作成設定を保存できませんでした。"));
    }
    Ok(text)
}
#[test]
fn validate_total_and_memory() {
    for bad in [
        "",
        "63",
        "-1",
        "+512",
        "4096.0",
        "2097152",
        "18446744073709551615",
    ] {
        assert!(target(bad).is_err());
    }
    let old = target("3072").unwrap();
    let new = target("4096").unwrap();
    assert_eq!(new - old, 1 << 30);
    assert!(check(old, new, 4608).is_ok());
    assert!(check(old, new, 4607).is_err());
    assert!(check(new, old, 8192).is_err());
    assert!(check(new, new, 0).is_ok()); // ディスク拡張後の NTFS 再試行
    assert!(check(old - 1, new, 8192).is_err());
}

#[test]
#[ignore = "Requires administrator, bundled AIM and an unused T: drive"]
fn online_expansion_preserves_open_file() {
    use std::{
        fs::OpenOptions,
        io::{Read, Seek, Write},
        os::windows::fs::OpenOptionsExt,
    };
    assert!(aim::inspect("T:").unwrap().available);
    let created = aim::create("T:", "128", "NTFS", Memory::Virtual, false).unwrap();
    let id = aim::inspect("T:").unwrap().id.unwrap();
    assert_eq!(
        std::path::PathBuf::from(String::from_utf16_lossy(&id).trim_end_matches('\0')),
        created.root
    );
    let attempt = std::panic::catch_unwind(|| {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(created.root.join("check.bin"))
            .unwrap();
        let pattern: Vec<u8> = (0..1048576).map(|i| (i % 251) as u8).collect();
        file.write_all(&pattern).unwrap();
        file.sync_all().unwrap();
        let (mode, number, bytes) = aim_query::device(&id).unwrap();
        assert_eq!((mode, bytes), (Memory::Virtual, 128 * MIB));
        execute("T:", &id, number, bytes, 192 * MIB).unwrap();
        assert_eq!(aim_query::device(&id), Some((mode, number, 192 * MIB)));
        assert_eq!(aim::inspect("T:").unwrap().id.as_ref(), Some(&id));
        file.rewind().unwrap();
        let mut read = vec![];
        file.read_to_end(&mut read).unwrap();
        assert!(pattern == read);
        file.write_all(b"after").unwrap();
        file.sync_all().unwrap();
        assert_eq!(file.metadata().unwrap().len(), MIB + 5);
    });
    aim::remove("T:", id, || Ok(false)).unwrap();
    if let Err(e) = attempt {
        std::panic::resume_unwind(e);
    }
}
