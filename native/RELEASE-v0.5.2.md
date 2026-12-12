# Codex 用量助手 Rust v0.5.2

Windows x64 正式版。此版本使用独立的 `native-v0.5.2` 标签，仓库的 Latest 保留给旧版 v1.4.72。

## 本版更新

- 优先显示 5 小时和本周剩余额度、下次重置时间。百分比使用定宽数字，低额度有文字提示。窄窗保留额度和操作，详情提供精确累计 Token、完整重置时间和重置券信息。
- 保留原有刷新、设置、下载和分析。打开助手的详情窗口时保持与已经确认的 Codex 窗口关联。
- 同时仅运行一次 UIA 探测，窗口变化时丢弃过期结果，结束探测时释放进程组。用量读取异常后可以刷新恢复。

## 下载、安装和回退

下载 `CodexUsageOverlay-native-0.5.2-win-x64.zip` 并解压。也可下载同名 `.exe`。按 `SHA256SUMS.txt` 校验下载，PowerShell 可用 `Get-FileHash -Algorithm SHA256 <文件路径>`。

首次切换时，仅从托盘退出旧用量助手。保持 Codex 会话和配置，在解压目录运行以下 PowerShell 命令，然后查看结果文件。

```powershell
$result = Join-Path $PWD 'switch-result.txt'
$exe = (Resolve-Path '.\CodexUsageOverlay-native-0.5.2-win-x64.exe').Path
Start-Process -FilePath $exe -ArgumentList @('--activate-native', ('"{0}"' -f $result)) -Wait
Get-Content -Encoding UTF8 -LiteralPath $result
```

该入口为当前用户设置 Codex 联动，在 `%LOCALAPPDATA%\Programs\CodexUsageOverlayNative` 安装程序与回退快捷方式，并在 `legacy-backup` 保留旧助手和启动项。恢复旧助手可双击同目录的「回退到旧版用量助手」。当前 Rust 配置存于 `%LOCALAPPDATA%\CodexUsageOverlayNative\settings.ini`。

已经安装旧 Rust 版时，先让当前 Codex 会话在合适时机正常结束，并确认其助手已退出。把固定目录中的 `codex-usage-overlay-native.exe` 复制到另一个安全位置备份。校验新包后，将下载的 EXE 复制到固定目录，使用原运行文件名 `codex-usage-overlay-native.exe`，保留设置和计划任务。下次启动 Codex 时确认用量栏出现。若要恢复此前的 Rust 版本，在 Codex 和助手正常退出后将备份复制回原位置。

## 验证范围

- 检查了深浅色、100% / 125% / 200%、长数字、窄窗、低额度和无数据。受控测试覆盖 30 分钟持续刷新、显隐、详情、异常恢复和子进程释放。
- 本机 30 分钟采样期间 Codex 最小化。前台长时间绘制、持续 UIA 以及此版本的自然冷启动还需要现场观察。
- v0.5.2 的更新检查只查询仓库 Latest，并且要求 `native-v` 标签、同架构 EXE 和 GitHub SHA-256。由于 Latest 仍指向旧版，当前 Rust 用户请从本发行页手动下载。本版提供 Windows x64。
