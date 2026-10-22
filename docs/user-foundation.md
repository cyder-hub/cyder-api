# Downstream User foundation

Cyder remains a single-administrator gateway. Admin, manager and ordinary
user identities can issue their own API Keys for downstream callers, subject to one global
per-User Key-count policy. A downstream **User** is an ownership and governance
aggregate with a browser login, seven personal console pages plus Profile.
Fixed manager accounts operate assigned management functions; ordinary user
accounts have no management access. There is no tenant, team, workspace or
editable permission model. The current contracts are
[Manager User OpenAPI](openapi/manager-user.openapi.yaml),
[self account OpenAPI](openapi/self-account.openapi.yaml), and the
[User console guide](user-console.md).

## Fixed browser identities and permissions

The sole admin is enabled, nondeletable and cannot change role. Creation still
defaults to user. Role is read from the current User/session/credential epoch,
never inferred from username or a JWT claim alone. The fixed domain matrix
maps management authority to the exact HTTP method and Axum matched route;
unknown operations cannot authorize manager. There is no configurable RBAC.

| Operation | admin | manager | user |
| --- | --- | --- | --- |
| Own console, Keys, password, TOTP and recovery | Own User only | Own User only | Own User only |
| Providers/upstream credential CRUD, physical/Logical Models, discovery/import/batch, price simulation, Rate Cards/schedules/adjustments/FX, Provider balance queries | Yes | Yes | No |
| Provider/model Request Patch read/write, preview, apply and explain | Yes | Yes | No |
| Groups/rules/default Group and all memberships | Yes | Yes | No |
| Global records/statistics/cost, saved Artifact bodies and runtime operations | Yes | Yes | No |
| Upstream credential plaintext reveal | Own secret_governance approval | Own secret_governance approval | No |
| Formal diagnostics and reading current consumer setting | Yes | Yes | No |
| Changing diagnostic consumer Key | Yes | No | No |
| Account creation/metadata/state, other-User password reset, manager ↔ user conversion and other-User TOTP clear | Yes | No | No |
| Other-User wallet/plan/shared RPM/concurrency/Key governance and global Key-count policy | Yes | No | No |
| Unclassified/system governance, including the authenticated unavailable Portable boundary | Yes | No | No |

Manager membership selection uses `GET /api/admin/user-groups/users` and its
six-field safe projection. Membership GET/PATCH under `/api/admin/user/{id}/groups`
does not authorize User details, wallet/limits, credential state or Key options.
Manager diagnostics read the saved identity and availability without fetching
User/Key selectors. Formal execution still admits and charges the selected
Key's owning User; neither manager nor admin bypasses that governance.

Every enabled identity may enroll/replace/disable its own encrypted USER_V1
TOTP binding. Bound identities require TOTP at login and secondary verification;
unbound ones use their password for secondary verification. Recovery requires
that exact User's username, current password and one-use recovery code, then
replaces the binding/codes. Recovery invalidates only that User's sessions.
Provisioning labels use the immutable username. Self password change checks
the current password; admin and all TOTP-bound identities additionally require
`change_password` approval. Unbound manager/user may prove the password directly.
`logout_all` and `totp_manage` are self scopes for every identity;
`secret_governance` permits admin/manager only. All approval tickets are one-use,
300-second, and bound to User, role, session, credential epoch and action scope.

Only admin can independently change manager ↔ user (`user_role_change`) or clear
another manager/user's TOTP (`user_totp_clear`). Both commands require the
actor's own secondary verification and business plus credential revision CAS.
They atomically advance the target credential epoch and revoke its browser
sessions; old login/setup/recovery challenges and approval tickets then fail.
Role conversion preserves the User ID, username, Key credentials, wallet,
limits, Groups, immutable history and TOTP/recovery binding. TOTP clear removes
the binding and recovery codes. Password reset preserves TOTP. Successful
create/reset passwords appear once; they are normal passwords with no mandatory
first-login change. If a response is lost, inspect current state and use the
explicit recovery command; uncertain mutations are not automatically replayed.

Epoch publication and owner cache invalidation complete after a committed
command even if the HTTP waiter is cancelled. This fences new browser commands;
it cannot undo an already committed command or accepted proxy stream.
Downstream API Key authentication stays independent of browser sessions.
See [Web authentication OpenAPI](openapi/web-auth.openapi.yaml),
[User operations OpenAPI](openapi/manager-user.openapi.yaml), and
[web security](web-security-client-identity.md).

## Current revision and membership contracts

User identity/metadata revision and `user_admission_policy.revision` are independent. A User update requires both `expected_revision` and `expected_policy_revision`; unchanged values do not advance either revision. Shared RPM/concurrency changes preserve counters and active leases in Memory and Redis. `policy_revision` is returned with the User. Password/role/TOTP commands continue to use their own credential/security CAS.

Global Key capacity and default Group are two typed `system_setting` rows, each with its own value revision. They do not create a generic config API. Membership PATCH sends `add_group_ids` and `remove_group_ids`; sets must be disjoint and use stable Group IDs. It applies a delta without replacing unrelated memberships or requiring a global revision. Group publication remains fail-closed through commit and complete snapshot publication. `access_state_id` is a process-local opaque equality token; do not sort it or persist it as a database revision. Key names may repeat; `key_mask` is the only Credential display field.

Startup encryption rotation pages through every retained User role, including disabled identities, before removing the previous key. It preserves TOTP AAD, step and binding. A malformed row remains unavailable and unchanged while other valid Users continue preparation; it is never silently treated as an unbound account.

## Ownership and request behavior

Each User has an immutable, unique username of 1–64 ASCII lowercase letters,
digits, underscores or hyphens (`^[a-z0-9_-]{1,64}$`), an editable nickname
and enabled state. The sole administrator is a separate User with role `admin`;
role is not inferred from username, and management cannot disable or reset its
password. Other identities have fixed role `manager` or `user`; every enabled identity
may maintain its own password and TOTP. Only admin converts manager ↔ user,
using an independent security command rather than ordinary metadata update.
Each User owns one CNY or USD wallet and can own multiple
Keys. Username, wallet currency and Key ownership cannot be changed through
the Manager API. Key names, masked credential identifiers and enabled/expiry
state remain on each Key. User Groups now own current physical and Logical
Model authorization; the old Key version/ACL tables are absent after step 28. A Key can be
rotated, given a new secret or revoked; there is no User or Key delete route.

Proxy authentication resolves the presented credential to its Key and User.
Key disabled/expired/revoked state remains a Key check. Group model access,
User disabled state, shared RPM and shared concurrency are User checks across all of that User's
Keys. The User wallet supplies balance admission and exact settlement across
those Keys. Key request/token daily or monthly quotas and per-Key wallet
admission are absent from the current runtime. There is no alternate admission
path for a second Key when a User limit is reached. A policy change fences new
admission; a request already committed to admission completes or is canceled
according to its existing request/stream lifecycle and still settles once.
An in-flight settlement can leave a negative wallet after an operator sets the
balance to zero; later wallet-enabled admission uses the new balance.

User wallets use integer micros at the Manager boundary and exact picos in
the ledger. Manual `ADD`, `DEDUCT` and `SET_TO` adjustments require a
unique `operation_id`; retrying the same operation is idempotent. A User plan
can make an optionally capped `FIXED_GRANT` or `TOP_UP_TO` grant on a daily, weekly or
monthly boundary in the application timezone. Plans are versioned and updated with `expected_revision`. Saving does not implicitly enable a plan; enable and disable are separate commands. A blank fixed-grant cap is unlimited and a positive cap may be below the grant amount. The User enable flag remains separate from plan enablement. The first eligible grant
and a simultaneous debit are serialized through wallet ownership. There is
no credit transfer between Users, checkout, payment processing, or end-user
billing portal.

New terminal requests write **Evidence V22** with actual User, Key Root and saved Credential ownership. The four core request tables hold immutable root/data/tool/Artifact facts, saved usage/pricing JSON and exact valuation/cost/wallet summaries; the same transaction posts at most one real debit. Legacy Usage/Cost/Settlement tables are not current read models. There is no Key metadata-version identity. Current Key/Provider names can change while saved Credential masks and model versions preserve historical identity. Personal views never expose upstream Credential details. Whole-request statistics read saved facts directly, with no rebuildable projection or Manager Key rank panel. Prometheus has no User/Key identity labels.

Current step 29 reaches 55 business tables/489 columns, clears its approved 26-table old request/financial graph, zeros User wallets, disables retained plans and revokes all old browser sessions. It preserves Source28 model modes/card bindings, calendars, adjustments, passwords and TOTP. Only upgrades crossing historical step 28 first apply its `VALUATION_ONLY`/no-card reset. New V22 facts and new sessions survive repeated Current 29 startup. No effective USD/CNY fact blocks model dispatch in every accounting mode; initialize FX through management. Earlier preservation statements below belong to their historical boundaries. See [phase-two upgrade](database-refactor-phase2-upgrade.md), [usage accounting](home-usage-accounting.md), and [Prometheus](prometheus-metrics.md).

## Manager workflow

Only admin opens account governance in **Users**: create a User with currency and opening balance; search by
name or Key prefix/last four; edit nickname, state and shared RPM/concurrency;
inspect/adjust the wallet through the User-scoped
`/api/admin/user/{user_id}/wallet` routes; review its last-30-day request, known-token and
wallet-debit summary; manage the plan; then issue and maintain subordinate
Keys. The wallet is keyed directly by `user_id`; there is no separate current account identity or close status. The service checks User ownership. The summary uses the application timezone and links to the full
User-filtered Usage Statistics page. A former Key deep link resolves its owner with
`GET /api/admin/user/keys/{key_id}/owner` before opening that User.
Admin and manager manage Group rules, memberships and the optional default
Group for newly created Users. Only admin changes the global Key-count setting. Existing Users receive no group automatically when migrating or when
the default changes; a User with no active Group cannot call a model.
Creating a User requires a one-use `user_create` approval and atomically
returns a generated password once; the form reads the configured default wallet
currency (USD unless YAML selects CNY) and permits an explicit choice. Historical
Users with no password show `has_password=false` and can be initialized one at
a time with a `user_password_reset` approval and credential-revision CAS.
The same reset is the recovery path if a create/reset response is lost after
commit. It returns a fresh password once and revokes only that User's sessions.
Key issue, update, rotate, secret replacement, reveal and revoke require a
separate one-use `secret_governance` approval. Plaintext Key material returned by issue/rotate/set/reveal is treated
as a secret by the browser. User metadata changes, wallet adjustments and plan
edits still require Manager authentication and their normal revision or
idempotency checks. A malformed command returns Manager code `1001`; a
missing User/Key returns `1002`; username, credential, revision or
wallet-operation conflicts return `1101` (HTTP 400); a credential that
cannot be revealed returns `1004` (HTTP 409). Authentication and
reauthentication failures use the Manager auth contract. The server can report
a known committed account command whose result cannot be returned as code `1547`,
a wallet receipt as `1548`, a replenishment plan as `1549`, and a subordinate Key
as `1550` (HTTP 503, `committed=true`, stable owner/resource IDs and actual
revision). Operator recovery reads the saved resource before a new command;
creation and secret-producing commands are never automatically replayed.

The global `/ai/manager/api/api_key` and
`/ai/manager/api/credit-accounts` trees remain closed historical routes. Their former OpenAPI
document names are [tombstones](openapi/manager-api-key.openapi.yaml) and
[tombstones](openapi/manager-credit-account.openapi.yaml). The downstream
`GET /ai/account/balance` route remains: a Key authenticates the
caller and the response reads its owning User wallet, without a separate Key
account. This read does not consume RPM/concurrency or create request evidence.

## Historical login upgrade (step 18)

Step 18 added browser credentials and the sole `admin` User to the paired
SQLite/PostgreSQL chain. Supported sources at that step were the prior 16-step
baseline, 17-step User foundation, and 18-step database. Historical ordinary
Users retain their IDs, Keys, wallets, limits, plans, and immutable facts; they
have no password until an administrator individually initializes one. The
old administrator password verifier, TOTP state and unused recovery codes move
to the fixed `admin` User. Old Manager sessions are invalid; sign in again with
username `admin`. The new admin wallet starts at zero in the configured default
currency (USD unless YAML selects CNY). No existing wallet is converted and no
downstream API Key requires reissue. See [Deployment](deployment.md) for the
stop/backup/copy verification, fixed-route cutover and rollback boundary.

## Historical User console upgrade (steps 19–20)

Step 19 adds Groups, membership/default
policy and a singleton Key-count policy without changing User/Key identity,
wallets or immutable request/ledger facts. Existing Users have no Group
membership and old per-Key model ACL rows do not authorize requests. Assign
Groups and verify direct and Logical model access before restoring downstream
traffic. A default Group applies only to Users created after it is selected.
The policy starts at five non-revoked Key roots per User and never revokes
existing Keys. See [Deployment](deployment.md) for the backup, rehearsal and
rollback sequence, and [User console](user-console.md) for access precedence,
Key capacity and personal-page behavior.

Step 20 adds encrypted User sensitive-content policies and immutable request
summary adjuncts. It enables no rules automatically and leaves prior evidence
digests and settled amounts unchanged. At that historical stage the paired chain had 20 steps. At that historical stage startup accepted empty and supported contiguous 16- through 22-step registration; Current supports empty databases, contiguous 16–28 prefixes and Current 29 validation.
See [Sensitive content](sensitive-content.md) for policy ownership, rotation,
coverage and fixed resource limits.

## Historical roles and personal statistics upgrade (steps 21–22)

The current paired chain has 29 migrations; the following step-21/22 description is historical. Step 21 changes
only role/TOTP constraints and adds fixed manager/User security contracts.
It preserves identifiers, password verifiers, encrypted bindings/recovery,
sessions, wallet, Keys, Groups and historical facts; migration itself does not
revoke sessions. Only subsequent security commands invalidate their target.
An old 20-step binary rejects the newer registration.

Historical step 22 created/reset personal statistics projections. Historical step 27 removed the approved derived tables while preserving its source facts. Steps 28/29 later perform their separately approved resets. Current whole-request personal reads aggregate native V22 summaries and actual posted wallet facts with explicit usage/pricing/settlement coverage; no rerating, rebuild or extra debit occurs. See [usage accounting](home-usage-accounting.md) and [deployment](deployment.md).

Rehearse on an isolated restored copy, stop all old writers/admission, and
back up the full database, selected YAML/Secrets, Artifact/cache namespace and
matching old binary. Before new traffic, restore the entire matching old set
for rollback. After new traffic, preserve the current database and newly
accepted evidence/ledger facts; recovery needs a validated fact-preserving
repair. No destructive downgrade or old-binary in-place fallback is supported.

## Historical User foundation upgrade

Schedule a maintenance window and stop proxy traffic before upgrading. Back
up the entire database with its native backup tool, selected Secret-bearing
YAML, encryption keys, Artifact namespace and cache namespace; verify that
the database backup can be restored to a separate instance. Keep the backup
and old binary isolated from the candidate. The paired SQLite/PostgreSQL
chain adds User foundation as **step 17** to a valid 16-step source. The
transactional migration creates a User and wallet owner for each retained
Key/account, carries the Key credential/ACL and prior evidence forward without
changing immutable request facts, then publishes the new runtime contract.
The source-only migration chain rejects a database with the step-17 marker.

Start the new binary on the candidate after migration; verify User/Key counts,
wallet balances, a Key-authenticated balance read, User admission and an exact
settlement, Request Record attribution, and User statistics. Monitor Evidence
Writer, statistics pending count, runtime governance and the then-current 13-task
Supervisor. Test the new proxy routes before reopening traffic. The
[capacity report](capacity-acceptance.md) records a one-million-row,
20-request/s SQLite and PostgreSQL 17 rehearsal, including shared User
attribution and Chrome visibility.

An old 16-step binary rejects an upgraded step-17 database on startup. There
is no automatic down migration or in-place old-binary fallback. **Before any
new traffic is admitted**, rollback may restore the complete pre-upgrade
database/configuration and matching binary/Artifact/cache namespaces as one
set. **After new traffic is admitted**, stop admission and retain the current
database and all newly accepted request and ledger facts. Do not restore the
old backup over them; recovery then requires a separately validated repair
that preserves those facts. The rehearsal used disposable local SQLite and
loopback PostgreSQL 17 only; it did not migrate production data. See
[Backend architecture](backend-architecture.md) for owner boundaries.

管理账号和组写入的操作记录与各自业务事务原子提交。角色变更及管理 TOTP
清除保留实际提交的业务 revision 和 credential revision；密码命令记录其
credential revision。密码、epoch、审批票据、TOTP 材料和恢复码不进入记录。
管理身份的本人密码、TOTP、恢复及全会话撤销只记录自己的 SELF 操作，普通
User 自助和登录仍不进入全站管理审计。共享仓储在事务内再次核对当前归属及
角色，不能选择普通 User 来源绕过管理记录。

账号创建或更新返回 `503 / 1547 USER_COMMITTED_RESULT_UNAVAILABLE` 时，
`committed=true` 和 `resource` 给出已保存的 User ID 与业务 revision。按该 ID
读取当前状态后再执行新命令，不自动重放创建。创建的一次性密码未取回时，
由管理员显式重置密码后交付。角色/TOTP 命令继续使用各自既有的双 revision
回执及已提交/未知结果分类。

管理 Key 生命周期、全局数量策略、User 钱包调整及补充计划均要求服务器当前
授权来源，在实际业务事务内追加操作记录。个人 Key 的 create/rotate/revoke
仍使用当前本人 User、session 和 credential epoch，三种角色都不把个人 Key
自助扩成全站管理审计；共享仓储在写事务内再次核对活跃会话和原归属。

钱包证据从账户锁内的真实收据绑定 operation UUID、操作、请求金额、实际
变动和币种；不保存自由 reason。同 operation_id 的重放保留原收据，不再
追加金融事实或第二次 COMMITTED。新零变动收据照实记录 0 和原余额 revision，
不伪造账本款项。计划启用的原补充周期、PERIODIC_GRANT 和余额投影仍与计划、
审计同事务，定时补充执行不冒充管理员命令。管理 HTTP 响应取消后，原 owner
继续完成已接纳变更、实际发布及已知审计阶段；发布/读回失败只返回已保存回执。

管理端上游凭据及 User Key reveal 保留本人一次性 Secret governance 审批。
资源归属验证后，先持久提交 `READ_STARTED`，再解密并释放响应；保存请求/
响应 Artifact 的正文与下载也必须先记访问，再打开对象。审计不可用时不返回
Secret 或保存正文（Artifact 返回 HTTP 503/code 1312）；普通元数据查询不扩成
敏感正文访问。记录只包含封闭类别和稳定目标身份，不复制正文、凭据或对象路径。
`READ_COMPLETED` 只表示服务端已输出全部响应字节；Artifact 还须通过完整性
验证和实际状态写回；PARTIAL capture 仍表示部分保存，不因此变为原始全文完整。
它不证明客户端完整收取或人工阅读。响应提前丢弃、实际
断连、对象打开/读取/校验/写回失败追加 `READ_INTERRUPTED`；终态追加失败保留
`READ_STARTED`。HEAD 不消费正文，不能据此记录完整读取。读取不宣称并发变化的
Key 元数据/凭据版本已经冻结。

正式诊断、Provider 连接检查和主动 FX 刷新，
均须在真实执行前提交 `STARTED`。授权角色、消费 Key 与其 User 所有权仍由
现行合同决定；已保存配置检查复用正式诊断，临时检查只增加操作阶段，不生成
请求或金融证据。计划、发现和 dry-run 不记录虚构的管理变更。已知结果追加
`SUCCEEDED` 或封闭原因的 `FAILED`；取消或不确定结果追加 `UNKNOWN`。终态
写回失败保留 `STARTED`，下次启动只追加 `UNKNOWN`，不重跑原管理命令。
统计/费用修复和 USD 回填的当前路由与命令生产者已删除；历史操作枚举和记录保留可读。

诊断消费身份设置与实际 selector/revision、`COMMITTED` 同事务，每次接受的
重复选择仍递增 revision。该设置由执行时读取的权威单例生效。保存后的元数据
读回失败返回 `503 / 1236 MODEL_DIAGNOSTIC_SETTINGS_COMMITTED_RESULT_UNAVAILABLE`，
携带 `committed=true` 和已保存 revision；读回当前状态再修改，不自动重放。
启用自动汇率来源后的即时网络刷新有独立 `FX_REFRESH/STARTED` 屏障；该屏障
失败时配置仍已保存，沿用 1527 回执且不会开始网络刷新。

管理操作记录查询见 [Operation records OpenAPI](openapi/manager-operation-audit.openapi.yaml)。
`OperationAuditRead` 只允许 admin/manager 进入只读查询，返回内容仍按当前业务
`UserOperation` 过滤。manager 可查看获授类别中其他操作者的历史记录；SELF
记录只限当前本人。账号、钱包、Key 政策、诊断身份选择、通知配置和系统修复
记录不对 manager 开放，Actor/目标选项、总数、关联筛选及详情均沿用同一 scope。
已知但不可见 ID 与不存在使用相同 404/1002；不可见父操作链接为 null。
列表默认 50、最大 100，按发生时间与稳定 ID 倒序游标分页；结果/阶段筛选使用
当前末阶段。每份列表或选项取同一只读快照，选项各自最多 100 并报告截断，
不联查 User/Key 管理详情。查询不追加操作命令，不提供编辑、删除或导出。
钱包摘要的 picos 与 FX 摘要的有理数分子/分母通过十进制整数字符串返回，
避免浏览器数值舍入；冻结审计载荷及源/金融事实不变。

管理页位于 `/app/admin/operation-records`，admin/manager 使用同一固定导航入口。
发生时间范围、操作者、操作类型、稳定目标和当前阶段/结果可组合筛选；时间输入
保持草稿，显式应用后转换为浏览器时区对应的绝对时间，离散筛选即时生效。
详情展示安全摘要、阶段含义和当前权限允许的父/子操作、请求及资源关联入口。
账号 ID、角色或启用状态变化会取消旧请求并清空记录、选项、详情、筛选和游标；
迟到响应不能恢复旧账号的数据，同主体令牌刷新保留当前页面状态。
