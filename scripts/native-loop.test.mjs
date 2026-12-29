import test from "node:test";
import assert from "node:assert/strict";
import { existsSync, realpathSync, readdirSync, mkdtempSync, readFileSync, writeFileSync, rmSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { tmpdir } from "node:os";
import { execFileSync } from "node:child_process";
import { step, run } from "./native-loop.mjs";

const now = Date.parse("2026-01-01T12:00:00Z");
function fresh() {
  const end = "2026-01-01T13:00:00Z";
  return { at: now, plan: { otherActive:[], occupancyProof:"核对项目任务", signal:"continue", limit:4, reserveMinutes:5,
    start:"2026-01-01T11:59:00Z", end, history:[], tasks:[{
      issue:1, scope:"补合成样本", risk:"L1", owner:"a", reviewer:"b", model:"m", reviewModel:"r",
      minutes:1, deadline:end, after:[], offline:true, tree:"test", head:"a".repeat(40)
    }] } };
}
const start = s => step(s,{op:"init"},now);
const reply = (d,result = "pass") => ({op:"result",ticket:d.ticket,actor:d.actor,model:d.model,result,proof:"样本核对"});

test("先记账、巡检、退回原作者、独审到封存", () => {
  const s = fresh(), a = start(s);
  assert.equal(s.plan.history[0].result,"running");
  assert.equal(step(s,{op:"pulse"},now+5).action,"wait");
  const b = step(s,reply(a),now+6);
  assert.equal(b.actor,"b");
  const fix = step(s,reply(b,"fail"),now+7);
  assert.equal(fix.actor,"a");
  assert.notEqual(fix.ticket,a.ticket);
  const again = step(s,reply(fix),now+8);
  assert.equal(again.actor,"b");
  const done = step(s,reply(again),now+9);
  assert.equal(done.action,"complete");
  assert.equal(done.remaining,0);
  assert.throws(() => start(s));
});
test("原始回执不能重复消费，伪造、无证、用户返回、超时、时钟回退均停", () => {
  for (const patch of [{actor:"b"},{ticket:"?"},{model:"x"},{proof:" "},{op:"stop"}]) {
    const s = fresh(), a = start(s);
    assert.equal(step(s,{...reply(a),...patch},now).interrupt,"a");
  }
  const s = fresh(), a = start(s);
  step(s,reply(a),now);
  assert.equal(step(s,reply(a),now).interrupt,"b");
  for (const ms of [-1,60000,3600000]) {
    const x = fresh();
    start(x);
    assert.equal(step(x,{op:"pulse"},now+ms).action,"stop");
  }
});
test("失去巡检、重复失败和次数不足不续跑", () => {
  const x = fresh();
  x.plan.tasks[0].minutes = 5;
  start(x);
  assert.match(step(x,{op:"pulse"},now+91000).reason,/巡检/);
  const s = fresh(), a = start(s), b = step(s,reply(a,"fail"),now);
  assert.equal(step(s,reply(b,"fail"),now).action,"stop");
  const y = fresh();
  y.plan.limit = 1;
  assert.equal(start(y).action,"stop");
});
test("挂起只阻断依赖，独立项继续", () => {
  const s = fresh(), t = s.plan.tasks[0];
  s.plan.tasks.push({...t,issue:2,tree:"b",after:[1]}, {...t,issue:3,tree:"c"});
  const d = step(s,reply(start(s),"hold"),now);
  assert.equal(d.issue,3);
  assert.deepEqual(d.held,[1,2]);
});

function fixtureRoot() {
  if (process.env.AWM_TEST_TMPDIR) return process.env.AWM_TEST_TMPDIR;
  const root = realpathSync(tmpdir());
  // 部分 Linux 云环境把 .git 挂载在临时目录上层，生产检查仍须拒绝它。
  if (process.platform === "linux" && existsSync("/dev/shm")) {
    for (let dir = root; ; dir = dirname(dir)) {
      if (existsSync(join(dir, ".git"))) return "/dev/shm";
      if (dir === dirname(dir)) break;
    }
  }
  return root;
}

function fixture(t) {
  const root = fixtureRoot();
  const dir = mkdtempSync(join(root,"awm-loop-test-"));
  t.after(() => rmSync(dir,{recursive:true,force:true}));
  const tree = join(dir,"fixture"), batch = join(dir,"batch");
  mkdirSync(tree); mkdirSync(batch);
  const git = (...args) => execFileSync("git",args,{cwd:tree,encoding:"utf8"}).trim();
  git("init","-q","--template=");
  git("-c","user.name=test","-c","user.email=test@example.invalid","-c","commit.gpgsign=false",
    "-c","core.hooksPath=" + join(dir,"unused"),"commit","--allow-empty","-qm","fixture");
  const {plan} = fresh();
  plan.start = new Date(Date.now()-60000).toISOString().replace(/\.\d+Z/,"Z");
  plan.end = new Date(Date.now()+3600000).toISOString().replace(/\.\d+Z/,"Z");
  Object.assign(plan.tasks[0],{tree,head:git("rev-parse","HEAD"),deadline:plan.end});
  writeFileSync(join(batch,"plan.json"),JSON.stringify(plan));
  return {batch,tree,plan};
}
test("真实仓外记录只初始化一次，终态不可重启", t => {
  const {batch} = fixture(t);
  const a = run(batch,"init");
  assert.equal(a.action,"dispatch");
  assert.throws(() => run(batch,"init"));
  writeFileSync(join(batch,"result.json"),JSON.stringify(reply(a)));
  assert.equal(run(batch,"result").phase,"review");
  writeFileSync(join(batch,"STOP"),"");
  assert.equal(run(batch,"pulse").interrupt,"b");
  assert.equal(JSON.parse(readFileSync(join(batch,"handoff.json"))).action,"stop");
  assert.throws(() => run(batch,"pulse"));
});
for (const cause of ["改计划","改工作树","失效回执","残留锁"]) test(cause + " 不得派新任务", t => {
  const {batch,tree} = fixture(t);
  run(batch,"init");
  if (cause === "改计划") writeFileSync(join(batch,"plan.json"),"{}");
  if (cause === "改工作树") writeFileSync(join(tree,"extra"),"x");
  if (cause === "残留锁") {
    writeFileSync(join(batch,"journal","1.busy"),"x");
    assert.throws(() => run(batch,"pulse"));
  } else assert.equal(run(batch,"result").action,"stop");
});
test("仓库内部目录在首次写入前拒绝", t => {
  const {tree,batch} = fixture(t);
  const inside = join(tree,"mistake");
  mkdirSync(inside);
  writeFileSync(join(inside,"plan.json"),readFileSync(join(batch,"plan.json")));
  assert.throws(() => run(inside,"init"));
  assert.deepEqual(readdirSync(inside),["plan.json"]);
});
test("启动前计入其他会话，漏证、重号、超额一律拒绝", t => {
  const {batch,plan} = fixture(t);
  for (const change of [{occupancyProof:""},{otherActive:[1]},{otherActive:[2,3,4]},{otherActive:[2,2]}]) {
    writeFileSync(join(batch,"plan.json"),JSON.stringify({...plan,...change}));
    assert.throws(() => run(batch,"init"));
    assert.deepEqual(readdirSync(batch),["plan.json"]);
  }
  writeFileSync(join(batch,"plan.json"),JSON.stringify({...plan,otherActive:[2,3]}));
  assert.equal(run(batch,"init").action,"dispatch");
});
test("初始计划无效不占用记录，修正后可以正常初始化", t => {
  const {batch,plan} = fixture(t);
  for (const change of [{history:null}, {history:[{}]}, {limit:0},
    {tasks:[{...plan.tasks[0], head:"invalid"}]}, {tasks:[{...plan.tasks[0], head:"0".repeat(40)}]},
    {tasks:[{...plan.tasks[0], risk:"L2"}]}]) {
    writeFileSync(join(batch,"plan.json"),JSON.stringify({...plan,...change}));
    assert.throws(() => run(batch,"init"));
    assert.deepEqual(readdirSync(batch),["plan.json"]);
  }
  writeFileSync(join(batch,"plan.json"),JSON.stringify(plan));
  assert.equal(run(batch,"init").action,"dispatch");
});
test("已有停止文件时首次启动也只封存，不派工", t => {
  const {batch} = fixture(t);
  writeFileSync(join(batch,"STOP"),"");
  const result = run(batch,"init");
  assert.equal(result.action,"stop");
  assert.equal(result.used,0);
  assert.throws(() => run(batch,"init"));
});
test("封存保留挂起原因及未执行项", () => {
  const s = fresh();
  s.plan.tasks.push({...s.plan.tasks[0],issue:2,tree:"b",after:[1]});
  const handoff = step(s,reply(start(s),"hold"),now);
  assert.deepEqual(handoff.held,[1,2]);
  assert.deepEqual(handoff.tasks.map(t => t.status),["held","held"]);
  assert.equal(handoff.tasks[1].attempts,0);
});

test("下一次等待不超过十五秒且不越过单次截止", () => {
  const state = fresh();
  const { until } = start(state);
  for (const at of [now, now + 15000, now + 30000, now + 45000, until - 1]) {
    const pulse = step(state, { op: "pulse" }, at);
    assert.ok(pulse.waitMs > 0 && pulse.waitMs <= 15000);
    assert.ok(at + pulse.waitMs <= until);
  }
  assert.equal(step(state, { op: "pulse" }, until).action, "stop");
});
