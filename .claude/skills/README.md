# .claude/skills/

GPUI Kit 自带的两套规范，给在这个仓库里写界面代码的 AI 编程助手用：

| 目录 | 内容 |
|---|---|
| `gpui-kit/` | 编码规范：组件用法、状态归属、GPUI 机制、测试 |
| `gpui-kit-design-guides/` | 设计规范：布局、间距、颜色、交互状态、文案 |

Claude Code 会自动加载这两个技能；其他 AI 助手直接读这两个目录里的 `SKILL.md` 和 `references/`。

## 来源和许可

- 原样取自 <https://github.com/longbridge/gpui-kit> 的 `skills/` 目录，标签 v0.10.0（提交 f697c3133d55c64fa8a5b67926147fb3dadd276d），2026-11-21 下载，没有改动。
- 版本和 `vendor/gpui-kit-0.10.0` 一致。
- 许可：Apache-2.0，原文见 [LICENSE-gpui-kit-APACHE](LICENSE-gpui-kit-APACHE)。版权归 GPUI Kit / Longbridge。

## 注意

- 规范里会让 AI 去 gpui-kit.com 查组件 API。那是最新版文档，可能比这里锁定的 0.10.0 新；API 以 `vendor/` 里的源码为准。
- 升级 gpui-kit 时从新版本标签重新下载这两个目录，步骤见 `vendor/README.md`。不要手改这里的文件，项目自己的约定写在 `AGENTS.md`。
