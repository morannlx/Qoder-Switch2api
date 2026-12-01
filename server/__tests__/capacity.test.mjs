/**
 * 上游容量限制（RESOURCE_LIMIT）的识别回归测试。
 *
 * 钉住一件事：Qoder 用 HTTP 403 表达**两种完全不同的失败**——
 *  - 鉴权失败（token 无效）：真的该续期 / 该让客户端换凭据；
 *  - 容量限制（body.code 10605 / subCode RESOURCE_LIMIT / isQueued / serviceAvailable:false）：
 *    token 是好的，等一会儿或换个账号就好。
 *
 * 之前网关把所有 403 都当鉴权失败，还把 403 原样透传给客户端；
 * ZCode 见到 403 判定 auth_failed 且 retryable=false，整个 provider 被弃用，
 * 连本来正常的模型也跟着不可用。
 *
 * 运行：node --test server/__tests__/capacity.test.mjs
 */
import assert from "node:assert/strict";
import { test } from "node:test";

import { capacityDetail, isCapacityLimited } from "../proxy/gateway.js";

/** 用户实际遇到的报错原文（嵌套转义过） */
const QUEUED = String.raw`上游 HTTP 403: {"code":"10605","message":"{\"isQueued\":true,\"modelKey\":\"hmodel\",\"queueCount\":6684,\"queueType\":\"p2\",\"retryAfterSeconds\":30,\"serviceAvailable\":true,\"subCode\":\"RESOURCE_LIMIT\",\"waitTime\":272}","subCode":"RESOURCE_LIMIT"}`;

/** 未排队但服务不可用（用户后来遇到的） */
const UNAVAILABLE = String.raw`上游 HTTP 403: {"code":"10605","message":"{\"isQueued\":false,\"modelKey\":\"dfmodel\",\"queueCount\":0,\"queueType\":\"p2\",\"retryAfterSeconds\":30,\"serviceAvailable\":false,\"subCode\":\"RESOURCE_LIMIT\",\"waitTime\":0}","subCode":"RESOURCE_LIMIT"}`;

test("排队与服务不可用都识别为容量限制", () => {
  assert.equal(isCapacityLimited(QUEUED), true);
  assert.equal(isCapacityLimited(UNAVAILABLE), true);
});

test("真正的鉴权失败不被误判为容量限制", () => {
  assert.equal(isCapacityLimited(String.raw`上游 HTTP 403: {"code":401,"message":"invalid token"}`), false);
  assert.equal(isCapacityLimited("上游 HTTP 401: unauthorized"), false);
  assert.equal(isCapacityLimited(""), false);
  assert.equal(isCapacityLimited(null), false);
});

test("从报错里取出排队信息给用户看", () => {
  const queued = capacityDetail(QUEUED);
  assert.match(queued, /排队 6684 个请求/);
  assert.match(queued, /预计等待 272s/);
  assert.match(queued, /30s 后可重试/);

  // 未排队时不该编出「排队 0 个请求」
  const unavailable = capacityDetail(UNAVAILABLE);
  assert.doesNotMatch(unavailable, /排队/);
  assert.match(unavailable, /30s 后可重试/);
});

test("没有可解析字段时返回空串（调用方回退到「请稍后重试」）", () => {
  assert.equal(capacityDetail("RESOURCE_LIMIT"), "");
});

test("容量限制时排除已失败账号，避免反复选中同一个号", async () => {
  const { accountManager } = await import("../qoder/account.js");
  // 构造两个额度评分不同的账号（真实场景：5000 vs 4700，按额度分档只选高的那个）
  // 用真实实例的原型造一个隔离的 manager，避免碰全局账号库
  const mgr = Object.create(Object.getPrototypeOf(accountManager));
  mgr.accounts = [
    { id: "a1", edition: "domestic", group: "proxy", status: "active", securityOauthToken: "t1",
      quota: { total: 5000 }, lastUsedAt: 0 },
    { id: "a2", edition: "domestic", group: "proxy", status: "active", securityOauthToken: "t2",
      quota: { total: 4700 }, lastUsedAt: 0 },
  ];
  mgr.rr = {};
  mgr.cooldowns = new Map();

  // 不加排除：按额度分档，每次都选额度高的 a1
  const first = mgr.pick("domestic");
  assert.equal(first.id, "a1", "默认按额度优先选 a1");

  // 排除 a1 后：必须换到 a2，而不是又回到 a1
  const second = mgr.pick("domestic", { excludeIds: ["a1"] });
  assert.equal(second.id, "a2", "排除后应换号到 a2");
  assert.notEqual(second.id, first.id, "换号必须真的换");

  // 两个都排除：确实没有可用账号
  const none = mgr.pick("domestic", { excludeIds: ["a1", "a2"] });
  assert.equal(none, null, "全部排除后应返回 null");
});

test("容量限制时有网关内重试常量，且循环次数覆盖重试轮数", async () => {
  const fs = await import("node:fs");
  const src = fs.readFileSync(new URL("../proxy/gateway.js", import.meta.url), "utf8");
  // 常量存在
  assert.match(src, /const CAPACITY_RETRY_ROUNDS = \d+/, "缺少重试轮数常量");
  assert.match(src, /const CAPACITY_RETRY_DELAY_MS = \d+/, "缺少重试间隔常量");
  // 两条路径都用了 sleep + 重置 triedIds
  const sleeps = (src.match(/await sleep\(CAPACITY_RETRY_DELAY_MS\)/g) || []).length;
  assert.ok(sleeps >= 2, `流式与非流式都应等待重试，实际只有 ${sleeps} 处`);
  // 循环次数必须大于单轮账号数，否则没机会重试
  assert.match(src, /CAPACITY_RETRY_ROUNDS \* 3/, "循环次数应覆盖多轮重试");
});
