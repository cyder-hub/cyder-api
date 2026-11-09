# Downstream User foundation

Cyder remains a single-administrator gateway. Admin, manager and ordinary
user identities can issue their own API Keys for downstream callers, subject to one global
per-User Key-count policy. A downstream **User** is an ownership and governance
aggregate with a browser login, six personal console pages plus Profile.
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
| Provider/model Request Patch CRUD, re-enable, Explain and Registry | Yes | Yes | No |
| Groups/rules/default Group and all memberships | Yes | Yes | No |
| Global records/statistics/cost, saved Artifact bodies and runtime operations | Yes | Yes | No |
| Upstream credential plaintext reveal | Own secret_governance approval | Own secret_governance approval | No |
| Formal diagnostics and reading current consumer setting | Yes | Yes | No |
| Changing diagnostic consumer Key | Yes | No | No |
| Account creation/metadata/state, other-User password reset, manager ↔ user conversion and other-User TOTP clear | Yes | No | No |
| Other-User wallet/plan/shared RPM/concurrency/Key governance and global Key-count policy | Yes | No | No |
| Performance-log collection settings and export | Yes | No | No |

Manager membership selection uses `GET /api/admin/user-groups/users` and its
six-field safe projection. Membership GET/PATCH under `/api/admin/user/{id}/groups`
does not authorize User details, wallet/limits, credential state or Key options.
Manager diagnostics read the saved identity and availability without fetching
User/Key selectors. Formal execution still admits and charges the selected
Key's owning User; neither manager nor admin bypasses that governance.

Every enabled identity may enroll/replace/disable its own encrypted User-owned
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
state remain on each Key. User Groups own current physical and Logical
Model authorization. A Key can be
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

New terminal requests write/read **immutable request evidence**, binding actual User, subordinate Key and saved Credential ownership. The four immutable core tables have 30/29/28/14 columns and save ordinary owner P/W/U, usage/participation/pricing flags and JSON explanations, with zero/one/many actual tools. The same transaction posts at most one real debit equal to all owner W values. Cost projects P/U only for cost-included owners; wallet projects W/U only for positive W. There is no Key metadata-version identity. Current labels can change while saved Credentials and model versions preserve historical identity. Personal views expose their own actual wallet and permitted pricing, without internal cost or upstream credentials. All statistics aggregate ordinary columns only, with no projection, JSON read, rerating or Manager Key rank panel. Prometheus has no User/Key identity labels.

A fresh installation has 43 business tables and 386 columns. Its four typed
settings are initialized with the base; no accounts, Providers, models, Groups,
Rate Cards or FX are seeded. Initialize the admin through the browser, enter the
required resources and select an effective USD/CNY fact through FX management.
Missing FX blocks dispatch in every accounting mode. Wallet balances are read
from the database and updated atomically with posted transactions; there is no
balance cache or historical balance-reconciliation owner. See
[deployment](deployment.md), [usage accounting](home-usage-accounting.md) and
[Prometheus](prometheus-metrics.md).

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
Group for newly created Users. Only admin changes the global Key-count setting. Existing Users receive no group automatically when
the default changes; a User with no active Group cannot call a model.
Creating a User requires a one-use `user_create` approval and atomically
returns a generated password once; the form reads the configured default wallet
currency (USD unless YAML selects CNY) and permits an explicit choice. An administrator can reset a manager/user password with a
`user_password_reset` approval and credential-revision CAS. This is also the
recovery path if a create/reset response is lost after commit. It returns a fresh password once and revokes only that User's sessions.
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

The downstream `GET /ai/account/balance` route authenticates the caller's Key
and reads its owning User wallet. It does not consume RPM/concurrency or create
request evidence. See [balance response](provider-balance.md).

## 当前管理结果记录与安全边界

精选管理动作在真实结果形成后，独立尽力写入一条八列操作记录。内容是实际采用的
字段/集合/生命周期/秘密动作、准确不可变版本及金融回执引用；没有开始/结束阶段、
父子操作、审计准入、敏感释放屏障、补写队列或启动补UNKNOWN。记录失败仅安全warn，
不改变业务响应、事务、授权、当前会话及User/Key归属检查。

账号/角色/管理TOTP、Key生命周期、Group/成员、全局Key策略、人工钱包调整和计划
配置保留原业务事务与取消owner。钱包同operation_id重放不重复入账或新增记录；
零差额真实收据仍是已知结果。自动扣款/补充不记为管理员动作，金额和私密reason
不复制到操作记录。管理创建/更新的1547等已提交回执保持，读当前状态后再操作，
不自动重放；一次性密码/Key响应丢失按原显式恢复流程处理。

只有显式查看Provider凭据和管理User Key明文属于记录读取例外。本人一次性
secret_governance审批、角色/会话/归属仍必须通过；服务端获准释放后尽力记录
SecretReleased，秘密值不入记录，也不证明客户端收到或人已阅读。Artifact正文
读取无操作记录前置条件，原授权、对象完整性、状态及安全投影仍保持。三种身份的
个人密码、TOTP、恢复、退出和Key自助均不产生管理操作记录。

正式诊断、Provider检查、发现/预览、普通查询和显式/自动FX网络刷新不记管理日志。
诊断计划、证明、队列、断言和结果只在内存；实际派发仍产生请求及金融事实。
唯一持久选择为system_setting diagnostic.consumer_key_id，admin修改、manager读取/
执行，新安装初始为null/revision0，使用前须选择。设置的1236已提交读回失败回执保留，
不以操作记录失败改变设置或重放；即时FX刷新仍有原1527业务回执但无审计屏障。

管理记录仅admin/manager按当前固定业务权限读取，在总数、分页、options和详情
前过滤；manager成员关联只用最小User选择器，不能据此进入User/Key/钱包详情。
actor只保存User ID，当前名称明确标注；角色改变不使历史记录非法。目标同时精确
匹配root和批量显式项目的类别/ID，版本或金额中的数字不能命中目标。四结果为
SUCCESS/PARTIAL/FAILED/UNKNOWN，全Noop批量成功且0修改，存在未知项目则整体未知。
已提交后同步/读回失败保留Applied事实。缺失或禁止ID同404；无阶段及父子链接。

页面/app/admin/operation-records保留组合筛选、时间草稿、精确64位字符串ID、
默认50/最多100游标页、批量项分页和身份切换取消/清空，迟到响应不能回填新账号。
历史版本严格解析保存ID，不回退当前版本；缺失对象保留类型/ID与不可用。
见[操作记录](operation-audit.md)、[OpenAPI](openapi/manager-operation-audit.openapi.yaml)
和[部署说明](deployment.md)。
