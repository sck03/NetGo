# 当前重构与必要验证

日期：2026-12-01（Asia/Shanghai）。基线：`9f50550`，0.3.0-dev / API v2 / SQLite schema 9。按照项目审查执行修复与有边界的优化，只进行受影响路径的必要验证。之前的重构记录保留在 Git 历史；不迁移旧数据库、不提供旧客户端或 ABI 兼容。

## 正确性与客户端契约

- Web、Go、Windows 刷新成功后记录下一次刷新时间。账号到期截断凭据时不会每次请求/轮询都轮换，保留临近到期检查以发现管理员延长期限。失败遵守服务端退避，轮换结果未知时继续阻止业务使用旧令牌，过期与撤权不被刷新计划延长。
- 远控状态分离 remote_active 与 remote_ready。Android、Apple 在短暂 recovering 时保留已有会话；UI 不再抢先结束共享核心的恢复窗口。新建操作继续受 ready 限制，授权、租约、六秒 watchdog 和取消边界不放宽。Apple 协商/恢复状态不再显示为断开并开放重复连接。
- Web 设备、会话区独立显示成功/错误并提供重试；首次单区失败不隐藏另一有效区。删除成功后的本地状态与后续读失败保持独立。去掉跨区域冗余 revision，查询取消由各 LatestQuery 负责。
- Android/Apple 刷新主机失败保留清单和分页游标，成功后替换；站点切换与断开仍清空。Android 初始化等待超时按普通连接失败收尾，取消不误清新代次。
- Android 补齐小键盘数字、运算、分隔符、等号和 NumLock；Apple 修正小键盘回车 extended 标志。iOS 输入抽到 RemoteTouchInput，增加双指纵横滚动、鼠标悬停/按钮/滚轮与快捷菜单，开启系统间接输入标记。输入权限、失焦释放和共享队列边界保持不变。
- 新增跨语言 connection.json 契约样例，验证刷新时机、状态语义和远控路径；Windows 将刷新计划/路径规则抽到独立模块，正则复用。

## 性能、精简与架构

- 事务状态、记录和账号编辑比较改为类型明确的 Equal，消除热点反射比较和装箱分配。保留深克隆隔离、同一写事务内的授权校验与网关提交。字段覆盖测试保护新增字段不会因遗漏比较而丢失更新。
- 诊断堆/协程统计改用 runtime/metrics。Web 沿用已有卡片、分页和错误样式；未添加 UI 依赖。
- 删除没有当前应用调用的移动/控制器 Connect 包装，统一 ConnectMode；删除备份 Encrypt/Decrypt 重复包装和仅测试需要的非原地分支，测试改走实际 Create/Read/Restore。
- 本轮没有以减少体积为由删掉授权撤销、取消隔离、受限队列、硬件回退或恢复补偿。真实磁盘下的写连接竞争、文件传输并行时的键鼠/视频延迟尚未测量，未贸然调整同步级别或媒体协议。

## 必要验证

- Go 1.27.4：client、model、store、backup、mobile 的包测试带 race 通过；accounts/devices/session/identity/remote 的撤权、刷新、续租、版本和回滚定向回归带 race 通过；diagnostics 测试通过。受影响 Go 模块 vet 通过，Linux 目标 client/diagnostics/mobile 交叉 vet 通过。
- Node 26.13.1：认证/会话/管理状态/错误相关首轮 34 项通过；增加跨区域失败场景后单独重跑 sessions 的 8 项通过，共 35 个不同测试用例。vue-tsc（含未使用变量与参数）通过，Vite 生产构建通过；JS 137.79 kB（gzip 48.16 kB），CSS 10.05 kB（gzip 3.02 kB）。
- GCC 16.1：Go/Windows 共用契约中的 Windows 测试执行通过；HTTP Retry-After 定向执行通过；controller/control_protocol/transport 三个修改单元编译语法检查通过。未将语法检查写作完整 Windows 发布构建。
- Apple 工程生成检查确认 RemoteTouchInput 编入项目、iOS plist 包含间接输入配置。没有运行 Android/Apple SDK 构建、Linux GTK 构建、移动真机、跨设备媒体/弱网、真实磁盘并发或 72 小时稳定性验收。

## 分配基准

同机 Windows、内存 SQLite、仓库现有 200 账号夹具，无修改事务，每项 300ms：

| 路径 | 修改前 B/op | 修改后 B/op | 修改前 allocs/op | 修改后 allocs/op |
| --- | ---: | ---: | ---: | ---: |
| AccessMutation | 1,275,102 | 883,311 | 12,092 | 9,248 |
| SingleAdmissionKey | 1,093,007 | 737,304 | 9,783 | 7,561 |

分配字节分别减少约 30.7%、32.5%。这里只报告本地单次分配，不推断生产吞吐、常驻内存或尾延迟收益。

## 清理与交付

已核对 30 个清理目标，约 **546,133,700 字节（520.83 MiB）**，包含历史审查副本、Node 工具/依赖副本、旧测试二进制、64 MiB 传输夹具、构建日志及项目缓存。node_modules 是指向历史临时目录的联接，按联接本身处理，目标内容未重复计数。本地清单位于 `.cache/cleanup-current-plan.json`，不提交机器绝对路径清单。

自动审批审查拒绝批量删除；缩小为项目 `.cache` 内 9 个明确的测试程序和日志后仍拒绝，两次仅返回 `blocked by policy`。没有换用其他工具规避限制。**实际释放 0 字节**，上述产物仍在本机，清理未完成。有效源码、回归用例、版本锁、Git 历史、站点身份和共享系统工具链保留。项目内未发现旧业务数据库或被跟踪的旧安装包。

刷新远端后，本地与 GitHub 都只有 main，无其他分支需要合并删除。本轮提交 main，并使用 `[skip ci]` 避免触发未要求的全平台流水线。最终同步状态以提交后的 Git 检查为准。
