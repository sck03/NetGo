# 按实际成本优化

## 2026-12-13 文件库、远控心跳与网页

`BenchmarkDiskMixed` 每组 1,000 次操作，重复两轮。每次依次持久化 nonce、实际修改显示元数据、按索引读取身份。Windows 为 i5-9400F，Debian 13 为 Core 2 Duo E7500 双核、旋转磁盘。数值单位为毫秒，斜线分隔两轮。旧代码为 `639a9a6`。

| 并发调用者 | Windows 旧 P95 区间 | Windows 新 P95 | Windows 新 P99 | Debian 新 P95 | Debian 新 P99 |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 10 | 58–61 | 10.64 / 10.97 | 14.62 / 12.60 | 275.9 / 333.0 | 383.8 / 408.9 |
| 50 | 310–330 | 26.59 / 26.76 | 30.91 / 30.96 | 420.3 / 294.2 | 484.0 / 359.5 |
| 100 | 618–620 | 55.41 / 54.57 | 59.77 / 60.13 | 485.2 / 491.1 | 534.4 / 515.5 |

旧版在同一台 Debian 主机的 50 并发测试触发单次操作 10 秒截止时间，未产生有效分位数。新版两轮均完成，仍未达到该设备上 P95 小于 150 ms 的目标。基准不含公网、网关或 API 调用。`pool-wait-ms` 只累计 database/sql 池等待，应用排队计入端到端分位数，池等待为零时仍可能排队。

文件数据库保留 WAL 和 FULL 同步。短写入最多排队 128 项，每组最多 32 项，直接取已有任务。批次内用保存点隔离业务失败、取消和回调异常，提交成功后才返回成功。内存库与需要网关协调的事务不参加批处理。复测时避免同步构建或其他高负载任务。

Windows 上各跑 100 次，空闲主机心跳约 1.22 ms、22,457 B、304 次分配。VPN 续期全量快照约 2.768 ms、1,030,891 B，定向快照约 0.193 ms、10,941 B。16、128、1,024 个活动对象的定向续期约 0.200、0.192、0.206 ms。网页生产资源 gzip 后 JS 49.89 kB、CSS 3.05 kB。

```powershell
./scripts/run-local.ps1 go test ./internal/store -run '^$' -bench '^BenchmarkDiskMixed$' -benchtime=1000x -count=2 -timeout 480s
./scripts/run-local.ps1 go test ./internal/store -run '^$' -bench '^BenchmarkVPNRenew' -benchmem -benchtime=100x
./scripts/run-local.ps1 go test ./internal/remote -run '^$' -bench '^BenchmarkIdleHostHeartbeat$' -benchmem -benchtime=100x
```

## 2026-12-04 定向优化

撤销租约改用 `VPNLeaseUpdate` 活动依赖图，保留网关事务门禁。Windows/i5-9400F、100 次同等空回调的基准中，AccessMutation 约 906,569 B/op、9,252 allocs/op；LeaseRevocation 约 29,706 B/op、387 allocs/op。该测量只比较事务载入/克隆范围，不是生产容量或 HTTP 请求改善比例。

各桌面初始编码改为共享的 20 fps、0.8–6 Mbps 分辨率码率规则，1280×720 为 3.072 Mbps。传输优先处理输入/续租等交互消息，保留媒体顺序和当前 TLS 写重试，单通道 TCP 的丢包等待仍然存在。尚无本轮真实屏幕 CPU/GPU、帧延迟或自适应带宽数据。


## 2026-12-02 权限写事务

同一台 Windows / i5-9400F、同一内存 SQLite 样本包含 200 个身份、2 条 VPN 租约和 1 条活动远控会话。每个范围执行 50 次空业务回调，计时包含事务、读取、克隆及差异检查。

| 写入范围 | ms/op | B/op | 分配次数/op |
| --- | ---: | ---: | ---: |
| 通用访问变更 | 3.348 | 884,175 | 9,248 |
| 单个资源编辑 | 0.913 | 35,108 | 460 |
| 单个账号权限编辑 | 0.658 | 36,578 | 492 |

复测可运行 `./scripts/run-local.ps1 go test ./internal/store -run '^$' -bench '^BenchmarkVPNMutationScopes/(AccessMutation|ResourceEdit|PermissionEdit)$' -benchtime=50x`。本表衡量事务输入范围的成本。磁盘持久化及网关调用需单独测量。

## 文件数据库测量

数据库使用 WAL、FULL、单写连接和四个读连接；nonce、防重放和授权事务边界保留。优化之前先区分数据库写入等待、媒体解码/转换、显示调度和空闲唤醒，不用内存数据库结果推断磁盘吞吐。

`internal/store/disk_benchmark_test.go` 提供文件数据库混合基准：每次操作持久化 nonce、修改账号显示元数据，再做索引身份读取。可选 10/50/100 个调用者，报告端到端 p95/p99 和累计连接池写等待；临时数据库由测试框架在项目环境内回收。

```powershell
./scripts/run-local.ps1 go test ./internal/store -run '^$' -bench '^BenchmarkDiskMixed' -benchtime=1000x -count=1
```

2026-12-01 只执行 10 个调用者、100 次操作的短基准以验证测量路径。在本机 Windows / Intel i5-9400F 上，平均 2.83 ms/op、p95 56.83 ms、p99 70.12 ms，累计写等待 2444 ms。累计等待是各并发调用之和；平均吞吐摊销时间不同于单请求延迟。样本少，且未包含 VPN 网关、网络或远控心跳，不能作为生产容量、完整系统性能或优化前后提升的结论。

后续实机测量记录分辨率/帧率、CPU、内存、帧延迟、丢帧、休眠/网络切换及持续时长。当前有界帧池、背压和软件回退保留；未加入未经测量的零拷贝或新的硬件解码路径。
