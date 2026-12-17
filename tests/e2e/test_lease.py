"""End-to-end: a second compositor (B) on a DRM lease of the test device, fed by a supervisor;
then the real chain, where the primary compositor (A) offers a leasable output and the lease
agent hands it to B. Run with scripts/e2e.sh (needs tests/e2e/vkms.sh up)."""

import errno
import os
import signal
import unittest

import drm
import harness
from harness import Agent, AgentChannel, Compositor, Supervisor, wait_for

SKIP = harness.missing_prerequisites()
KEEP = bool(os.environ.get("HYPRSEAT_E2E_KEEP"))  # keep logs and runtime dirs


class Case(unittest.TestCase):
    def setUp(self):
        self.workdir = harness.workdir(self.id().rsplit(".", 1)[-1])
        self.procs = []
        self.master = drm.Master(drm.find_test_card())
        self.v1, self.v2 = self.master.pipes()

    def tearDown(self):
        result = getattr(getattr(self, "_outcome", None), "result", None)
        failed = bool(result and any(test is self for test, _ in result.errors + result.failures))
        for p in reversed(self.procs):
            p.stop()
        self.master.close()
        if failed or KEEP:
            print(f"\n  logs kept in {self.workdir}")
        harness.cleanup(self.workdir, keep=failed or KEEP)

    def spawn(self, proc, *args, **kwargs):
        self.procs.append(proc)
        proc.start(*args, **kwargs)
        return proc

    def compositor(self, name, config=""):
        return Compositor(name, self.workdir, config)

    def lease_v2(self):
        return self.master.lease(self.v2.objects)

    def assert_shows(self, comp, pipe, name):
        """comp has `name` as an enabled monitor and is scanning out on `pipe`."""
        wait_for(lambda: comp.monitors().get(name), 10, f"{comp.name} to show {name}")
        wait_for(lambda: self.master.scanout(pipe), 10, f"scanout on {pipe.name}")

    def assert_headless(self, comp, name):
        wait_for(lambda: name not in comp.monitors(), 10, f"{comp.name} to drop {name}")
        self.assertTrue(comp.alive(), f"{comp.name} died:\n{comp.tail()}")


@unittest.skipIf(SKIP, SKIP)
class SupervisedSession(Case):
    """B alone, the test being the lessor (as hyprseatd will be)."""

    def start_b(self):
        fd, lessee = self.lease_v2()
        b = self.spawn(self.compositor("B"))
        self.assertEqual(b.give_drm(fd), 0)
        os.close(fd)
        b.wait_ready()
        return b, lessee

    def test_runs_on_a_lease(self):
        b, _ = self.start_b()
        self.assert_shows(b, self.v2, "Virtual-2")
        self.assertEqual(set(b.monitors()), {"Virtual-2"}, "B must only see its lease")
        self.assertEqual(self.master.scanout(self.v1), 0, "B touched a pipe it does not hold")

    def test_survives_revocation_and_takes_a_new_lease(self):
        b, lessee = self.start_b()
        self.assert_shows(b, self.v2, "Virtual-2")

        for _ in range(3):
            self.master.revoke(lessee)
            self.assertEqual(b.revoke_drm(), 0)
            self.assert_headless(b, "Virtual-2")

            fd, lessee = self.lease_v2()
            self.assertEqual(b.give_drm(fd), 0)
            os.close(fd)
            self.assert_shows(b, self.v2, "Virtual-2")

    def test_lease_ends_with_the_session(self):
        b, _ = self.start_b()
        self.assertEqual(len(self.master.lessees()), 1)
        b.stop()
        wait_for(lambda: self.master.lessees() == [], 5, "lessee gone")

    def test_supervisor_loss_ends_the_session(self):
        b, _ = self.start_b()
        b.supervisor.close()
        wait_for(lambda: not b.alive(), 10, "B to exit without its supervisor")

    def test_rejects_bad_requests(self):
        b, _ = self.start_b()
        sup = b.supervisor
        # garbage, an fd that is not a DRM device, another GPU's... (here: a pipe), a stray fd
        self.assertEqual(sup.request(0, raw=b"\0" * 20), -errno.EPROTO)
        r, w = os.pipe()
        self.assertEqual(b.give_drm(r), -errno.EINVAL)
        self.assertEqual(sup.request(Supervisor.DRM_REVOKED, fd=w), -errno.EPROTO)
        self.assertEqual(sup.request(Supervisor.INPUT_ADD, fd=r, device=1), -errno.EINVAL)
        self.assertEqual(sup.request(Supervisor.INPUT_REMOVE, device=7), -errno.ENOENT)
        os.close(r)
        os.close(w)
        self.assertTrue(b.alive())
        self.assert_shows(b, self.v2, "Virtual-2")


A_CONFIG = 'hl.monitor({ output = "Virtual-2", leasable = true })\n'


@unittest.skipIf(SKIP, SKIP)
class MonitorRules(Case):
    """`hyprctl monitorrules` (Hyprland 0009): which monitors the configuration places itself, so
    that a seat's layout from Hyprseat leaves those alone."""

    CONFIG = """
hl.monitor({ output = "", mode = "preferred", position = "auto", scale = 1 })
hl.monitor({ output = "Virtual-2", position = "0x0", scale = 1 })
hl.monitor({ output = "desc:Nobody Such", position = "0x0" })
"""

    def test_rules_say_whether_the_configuration_set_them(self):
        fd, _ = self.lease_v2()
        b = self.spawn(self.compositor("B", self.CONFIG))
        self.assertEqual(b.give_drm(fd), 0)
        os.close(fd)
        b.wait_ready()
        wait_for(lambda: b.monitors().get("Virtual-2"), 10, "B to show Virtual-2")
        # at runtime, as Hyprseat places a screen the configuration does not name
        b.eval('hl.monitor({ output = "Virtual-7", position = "1024x0", scale = 1 })')
        # and into one it names: the rule stays the configuration's
        b.eval('hl.monitor({ output = "Virtual-2", scale = 1 })')
        rules = {r["output"]: r for r in b.hyprctl("monitorrules")}
        self.assertEqual(rules[""]["config"], True)
        self.assertEqual(rules[""]["monitors"], [], "the catch-all names no monitor")
        self.assertEqual(rules["Virtual-2"]["config"], True)
        self.assertEqual(rules["Virtual-2"]["monitors"], ["Virtual-2"])
        self.assertEqual(rules["desc:Nobody Such"]["monitors"], [])
        self.assertEqual(rules["Virtual-7"]["config"], False)
        # a reload: the configuration's again, and only those
        b.hyprctl("reload", as_json=False)
        wait_for(lambda: "Virtual-7" not in {r["output"] for r in b.hyprctl("monitorrules") or [{"output": "Virtual-7"}]},
                 10, "the runtime rule to go with a reload")
        text = b.hyprctl("monitorrules", as_json=False)
        self.assertIn("Monitor rule Virtual-2:", text)
        self.assertIn("config: yes", text)


@unittest.skipIf(SKIP, SKIP)
class InheritedRule(Case):
    """`inherit = true` (Hyprland 0010): a rule given at runtime for one screen starts as the one
    the screen has, so that what it leaves out stays (Hyprseat moving a screen keeps its scale,
    its bit depth, its colours)."""

    CONFIG = """
hl.monitor({ output = "", mode = "preferred", position = "auto", scale = 2, transform = 1 })
"""

    def test_what_the_rule_leaves_out_stays_as_it_was(self):
        fd, _ = self.lease_v2()
        b = self.spawn(self.compositor("B", self.CONFIG))
        self.assertEqual(b.give_drm(fd), 0)
        os.close(fd)
        b.wait_ready()
        wait_for(lambda: b.monitors().get("Virtual-2"), 10, "B to show Virtual-2")

        def mon():
            return next(m for m in b.hyprctl("monitors") if m["name"] == "Virtual-2")

        wait_for(lambda: mon()["scale"] == 2, 10, "the configuration's scale")
        b.eval('hl.monitor({ output = "Virtual-2", inherit = true, position = "100x50" })')
        wait_for(lambda: (mon()["x"], mon()["y"]) == (100, 50), 10, "Virtual-2 to move")
        self.assertEqual((mon()["scale"], mon()["transform"]), (2, 1), "the rest stays")
        rules = {r["output"]: r for r in b.hyprctl("monitorrules")}
        self.assertEqual(rules["Virtual-2"]["config"], False, "a runtime rule, gone with a reload")


@unittest.skipIf(SKIP, SKIP)
class LeasableOutput(Case):
    """A offers Virtual-2 (leasable monitor rule), the agent leases it for B."""

    def start_a(self, config=A_CONFIG):
        a = self.spawn(self.compositor("A", config))
        fd = os.dup(self.master.fd)  # A is the DRM master
        self.assertEqual(a.give_drm(fd), 0)
        os.close(fd)
        a.wait_ready()
        self.assert_shows(a, self.v1, "Virtual-1")
        self.assertEqual(a.monitors().get("Virtual-2"), False, "a leasable output is not part of A's desktop")
        return a

    def start_agent(self, a):
        agent = self.spawn(Agent(self.workdir, a, "Virtual-2"))
        agent.request()
        return agent

    def granted(self, agent):
        kind, fd = agent.next_event()
        self.assertEqual(kind, AgentChannel.GRANTED, f"agent:\n{agent.tail()}")
        self.assertGreaterEqual(fd, 0)
        return fd

    def chain(self):
        a = self.start_a()
        agent = self.start_agent(a)
        fd = self.granted(agent)
        b = self.spawn(self.compositor("B"))
        self.assertEqual(b.give_drm(fd), 0)
        os.close(fd)
        b.wait_ready()
        self.assert_shows(b, self.v2, "Virtual-2")
        return a, agent, b

    def test_b_gets_the_leasable_output(self):
        a, _, b = self.chain()
        self.assertEqual(set(b.monitors()), {"Virtual-2"})
        self.assertTrue(a.monitors().get("Virtual-1"))
        self.assertTrue(self.master.scanout(self.v1), "A stopped showing its desktop")

    def test_a_takes_the_output_back_and_offers_it_again(self):
        a, agent, b = self.chain()

        a.eval('hl.monitor({ output = "Virtual-2", leasable = false })')
        kind, _ = agent.next_event()
        self.assertEqual(kind, AgentChannel.FINISHED)
        self.assertEqual(b.revoke_drm(), 0)
        self.assert_headless(b, "Virtual-2")
        self.assert_shows(a, self.v2, "Virtual-2")  # back on A's desktop
        self.assertEqual(self.master.lessees(), [])

        a.eval('hl.monitor({ output = "Virtual-2", leasable = true })')
        fd = self.granted(agent)  # the agent still wants it: leased again as soon as offered
        self.assertEqual(b.give_drm(fd), 0)
        os.close(fd)
        self.assert_shows(b, self.v2, "Virtual-2")
        self.assertEqual(a.monitors().get("Virtual-2"), False)

    def test_b_back_from_a_suspend_lights_its_output_again(self):
        a, _, b = self.chain()
        self.assert_shows(b, self.v2, "Virtual-2")
        # what a resume can leave: the lessee's CRTC off (the console had it; the lessor unbound it)
        self.master.turn_off(self.v2)
        wait_for(lambda: not self.master.scanout(self.v2), 5, "Virtual-2 to go dark")
        self.assertEqual(b.supervisor.request(Supervisor.RESUMED), 0)
        self.assert_shows(b, self.v2, "Virtual-2")
        self.assertTrue(self.master.scanout(self.v1), "A stopped showing its desktop")

    def test_agent_crash_revokes_and_b_recovers(self):
        a, agent, b = self.chain()

        agent.kill(signal.SIGKILL)
        wait_for(lambda: self.master.lessees() == [], 10, "A to revoke the lease of a dead client")
        self.assertEqual(b.revoke_drm(), 0)
        self.assert_headless(b, "Virtual-2")

        agent = self.start_agent(a)
        fd = self.granted(agent)
        self.assertEqual(b.give_drm(fd), 0)
        os.close(fd)
        self.assert_shows(b, self.v2, "Virtual-2")

    def test_b_crash_frees_the_output(self):
        a, agent, b = self.chain()

        b.kill(signal.SIGKILL)
        kind, _ = agent.next_event()
        self.assertEqual(kind, AgentChannel.FINISHED)
        self.assertTrue(a.alive())
        self.assertEqual(a.monitors().get("Virtual-2"), False, "still reserved for leasing")

        # the agent still wants it, so it leases it again at once, for the next session
        fd = self.granted(agent)
        self.assertEqual(len(self.master.lessees()), 1)  # (ids are recycled: no telling old from new)
        b2 = self.spawn(self.compositor("B2"))
        self.assertEqual(b2.give_drm(fd), 0)
        os.close(fd)
        b2.wait_ready()
        self.assert_shows(b2, self.v2, "Virtual-2")

    def test_permission_is_enforced(self):
        config = A_CONFIG + (
            'hl.config({ ecosystem = { enforce_permissions = true } })\n'
            'hl.permission(".*/hyprseat-lease-agent", "drm-lease", "deny")\n'
        )
        a = self.start_a(config)
        agent = self.start_agent(a)
        kind, fd = agent.next_event()
        self.assertEqual(kind, AgentChannel.DENIED)
        self.assertEqual(fd, -1)
        self.assertEqual(self.master.lessees(), [])



SECOND = drm.find_test_card("hyprseat-test2")


@unittest.skipIf(SKIP or not SECOND, SKIP or "no second VKMS device (sudo tests/e2e/vkms.sh up)")
class TwoCards(Case):
    """A seat's screens on two graphics cards: a lease of each, one slot each in B (aquamarine 0012),
    the first card drawing for the second."""

    def setUp(self):
        super().setUp()
        self.master2 = drm.Master(SECOND)
        self.w1 = self.master2.pipes()[0]  # the second card's first screen (Virtual-5)

    def tearDown(self):
        self.master2.close()
        super().tearDown()

    def assert_shows2(self, comp, pipe, name):
        """comp has the second card's `name` as a monitor. Not whether it scans out: a second card
        shows what the first one draws through a copy, and aquamarine's copying renderer needs an
        EGL device of the card, which VKMS has not (a real card has: the physical test)."""
        wait_for(lambda: comp.monitors().get(name), 10, f"{comp.name} to show {name}")

    def test_b_drives_two_cards_from_the_start(self):
        fd1, _ = self.lease_v2()
        fd2, _ = self.master2.lease(self.w1.objects)
        b = self.spawn(self.compositor("B"))
        self.assertTrue(b.supervisor.device & Supervisor.FEATURE_DRM_SLOTS, "HELLO says it drives several cards")
        self.assertEqual(b.give_drm(fd1, slot=0, more=True), 0)
        self.assertEqual(b.give_drm(fd2, slot=1), 0)
        os.close(fd1)
        os.close(fd2)
        b.wait_ready()
        self.assert_shows(b, self.v2, "Virtual-2")
        self.assert_shows2(b, self.w1, self.w1.name)

    def b_log(self, b):
        logs = list(b.runtime.glob("hypr/*/hyprland.log"))
        return logs[0].read_text(errors="replace") if logs else ""

    def test_a_second_card_comes_and_goes_while_b_runs(self):
        fd1, _ = self.lease_v2()
        b = self.spawn(self.compositor("B"))
        self.assertEqual(b.give_drm(fd1), 0)
        os.close(fd1)
        b.wait_ready()
        self.assert_shows(b, self.v2, "Virtual-2")

        # another card: hotplugged. (Its screen does not come up on VKMS: a hotplugged second card's
        # output needs the copying renderer, see assert_shows2.)
        fd2, lessee2 = self.master2.lease(self.w1.objects)
        self.assertEqual(b.give_drm(fd2, slot=1), 0)
        wait_for(lambda: f"Starting backend for {SECOND}" in self.b_log(b), 10, "B to take the second card")
        # a card in two slots, or a slot's lease of another card: refused
        dup = os.dup(fd2)
        self.assertEqual(b.give_drm(dup, slot=2), -errno.EEXIST)
        self.assertEqual(b.give_drm(dup, slot=0), -errno.EXDEV)
        os.close(dup)
        os.close(fd2)

        # the second card's lease ends, and is granted again in its slot: the first card's screen
        # stays throughout
        self.master2.revoke(lessee2)
        self.assertEqual(b.revoke_drm(slot=1), 0)
        fd2, _ = self.master2.lease(self.w1.objects)
        self.assertEqual(b.give_drm(fd2, slot=1), 0)
        os.close(fd2)
        self.assertTrue(b.monitors().get("Virtual-2"))
        self.assertTrue(self.master.scanout(self.v2), "the first card stopped")

        # the first card's lease ends: B lives on with the second card (the first card still renders:
        # its render node is not part of the lease)
        self.assertEqual(b.revoke_drm(slot=0), 0)
        wait_for(lambda: "Virtual-2" not in b.monitors(), 10, "B to drop Virtual-2")
        self.assertTrue(b.alive(), b.tail())
        self.assertEqual(b.revoke_drm(slot=3), -errno.ENODEV)

    def test_the_agent_leases_on_each_card(self):
        # A on both cards, as a desktop on a hybrid laptop: Virtual-2 and the second card's first
        # screen leasable
        a = self.spawn(self.compositor("A", A_CONFIG + f'hl.monitor({{ output = "{self.w1.name}", leasable = true }})\n'))
        fd1, fd2 = os.dup(self.master.fd), os.dup(self.master2.fd)
        self.assertEqual(a.give_drm(fd1, slot=0, more=True), 0)
        self.assertEqual(a.give_drm(fd2, slot=1), 0)
        os.close(fd1)
        os.close(fd2)
        a.wait_ready()
        self.assert_shows(a, self.v1, "Virtual-1")

        agent = self.spawn(Agent(self.workdir, a, "Virtual-2", self.w1.name))
        agent.request()
        leases = {}
        for _ in range(2):
            kind, fd = agent.next_event()
            self.assertEqual(kind, AgentChannel.GRANTED, f"agent:\n{agent.tail()}")
            self.assertEqual(os.fstat(fd).st_rdev, agent.channel.card, "the card the agent names is the lease's")
            leases[agent.channel.card] = fd
        card1, card2 = os.stat(drm.find_test_card()).st_rdev, os.stat(SECOND).st_rdev
        self.assertEqual(set(leases), {card1, card2})

        b = self.spawn(self.compositor("B"))
        # the first named screen's card first: it draws
        self.assertEqual(b.give_drm(leases[card1], slot=0, more=True), 0)
        self.assertEqual(b.give_drm(leases[card2], slot=1), 0)
        for fd in leases.values():
            os.close(fd)
        b.wait_ready()
        self.assert_shows(b, self.v2, "Virtual-2")
        self.assert_shows2(b, self.w1, self.w1.name)
        self.assertEqual(a.monitors().get(self.w1.name), False, "not on A's desktop")

        # A takes the second card's screen back: that card's lease ends, the other stays
        a.eval(f'hl.monitor({{ output = "{self.w1.name}", leasable = false }})')
        kind, _ = agent.next_event()
        self.assertEqual((kind, agent.channel.card), (AgentChannel.FINISHED, card2))
        self.assertEqual(b.revoke_drm(slot=1), 0)
        wait_for(lambda: self.w1.name not in b.monitors(), 10, f"B to drop {self.w1.name}")
        self.assertTrue(b.monitors().get("Virtual-2"))
        self.assertEqual(len(self.master.lessees()), 1)
        self.assertEqual(self.master2.lessees(), [])

        # the agent lets everything go: both cards' leases end
        agent.release()
        kind, _ = agent.next_event()
        self.assertEqual((kind, agent.channel.card), (AgentChannel.FINISHED, card1))
        wait_for(lambda: self.master.lessees() == [], 10, "the first card's lease to end")


if __name__ == "__main__":
    unittest.main()
