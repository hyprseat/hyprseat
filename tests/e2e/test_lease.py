"""End-to-end: a second compositor (B) on a DRM lease of the test device, fed by a supervisor;
then the real chain, where the primary compositor (A) offers a leasable output and the lease
agent hands it to B. Run with scripts/e2e.sh (needs tests/e2e/vkms.sh up)."""

import errno
import os
import select
import signal
import socket
import struct
import time
import unittest
from pathlib import Path

import drm
import harness
from harness import Agent, AgentChannel, Compositor, Supervisor, wait_for

SKIP = harness.missing_prerequisites()
KEEP = bool(os.environ.get("HYPRSEAT_E2E_KEEP"))  # keep logs and runtime dirs


class Case(unittest.TestCase):
    CARD = "hyprseat-test"

    def setUp(self):
        self.workdir = harness.workdir(self.id().rsplit(".", 1)[-1])
        self.procs = []
        self.master = drm.Master(drm.find_test_card(self.CARD))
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

    def plug(self, pipe, yes):
        """Its monitor is switched on, or off (until the test ends)."""
        first = min(int(p.name.split("-")[1]) for p in (self.v1, self.v2))
        connector = int(pipe.name.split("-")[1]) - first
        status = Path(f"/sys/kernel/config/vkms/{self.CARD}/connectors/connector{connector}/status")
        self.addCleanup(status.write_text, "1")
        status.write_text("1" if yes else "2")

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


def leasable(output):
    return f'hl.monitor({{ output = "{output}", leasable = true }})\n'


A_CONFIG = leasable("Virtual-2")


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
class ScreenWithoutASize(Case):
    """`scale = "auto"` on a screen that gives no physical size, as projectors do (Hyprland 0012):
    before, it counted as a tiny one, and everything on it was twice as large."""

    CONFIG = """
hl.monitor({ output = "", mode = "1024x768", position = "auto", scale = "auto" })
"""

    def test_it_is_scaled_by_its_lines_alone(self):
        fd, _ = self.lease_v2()
        b = self.spawn(self.compositor("B", self.CONFIG))
        self.assertEqual(b.give_drm(fd), 0)
        os.close(fd)
        b.wait_ready()
        wait_for(lambda: b.monitors().get("Virtual-2"), 10, "B to show Virtual-2")

        def mon():
            return next(m for m in b.hyprctl("monitors") if m["name"] == "Virtual-2")

        self.assertEqual((mon()["physicalWidth"], mon()["physicalHeight"]), (0, 0), "the test screen gives none")
        self.assertEqual((mon()["width"], mon()["scale"]), (1024, 1))
        b.eval('hl.monitor({ output = "Virtual-2", mode = "3840x2160", scale = "auto" })')
        wait_for(lambda: mon()["width"] == 3840, 10, "Virtual-2 at 4K")
        self.assertEqual(mon()["scale"], 2)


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


class Lent(Case):
    """A offers a screen, `v2` (leasable monitor rule), the agent leases it for B."""

    def start_a(self, config=None):
        a = self.spawn(self.compositor("A", config or leasable(self.v2.name)))
        fd = os.dup(self.master.fd)  # A is the DRM master
        self.assertEqual(a.give_drm(fd), 0)
        os.close(fd)
        a.wait_ready()
        self.assert_shows(a, self.v1, self.v1.name)
        self.assertEqual(a.monitors().get(self.v2.name), False, "a leasable output is not part of A's desktop")
        return a

    def start_agent(self, a):
        agent = self.spawn(Agent(self.workdir, a, self.v2.name))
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
        self.assert_shows(b, self.v2, self.v2.name)
        return a, agent, b


@unittest.skipIf(SKIP, SKIP)
class LeasableOutput(Lent):
    def back(self, a):
        """A's VT is the one shown again."""
        self.master.back()
        self.assertEqual(a.supervisor.request(Supervisor.RESUMED), 0)

    def dark(self, why):
        wait_for(lambda: not self.master.lit(self.v2.crtc), 5, f"Virtual-2 to go dark {why}")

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

    def test_a_takes_back_an_output_switched_off_and_on_meanwhile(self):
        """To A it is another monitor then: the lease that has it ends all the same (Hyprland 0016)."""
        a, agent, b = self.chain()
        self.plug(self.v2, False)
        wait_for(lambda: "Virtual-2" not in b.monitors(), 10, "B to lose its screen")
        self.plug(self.v2, True)
        self.assert_shows(b, self.v2, "Virtual-2")
        a.eval('hl.monitor({ output = "Virtual-2", leasable = false })')
        kind, _ = agent.next_event()
        self.assertEqual(kind, AgentChannel.FINISHED)
        self.assertEqual(b.revoke_drm(), 0)
        self.assert_shows(a, self.v2, "Virtual-2")
        self.assertEqual(self.master.lessees(), [])

    def test_an_output_lent_at_runtime_stays_lent_across_a_reload(self):
        """The configuration read again says where the output goes on the desktop, not that it goes back
        there (Hyprland 0011): only a rule at runtime does."""
        config = 'hl.monitor({ output = "Virtual-2", mode = "1024x768@60", position = "3000x0", scale = 1 })\n'
        a = self.spawn(self.compositor("A", config))
        fd = os.dup(self.master.fd)
        self.assertEqual(a.give_drm(fd), 0)
        os.close(fd)
        a.wait_ready()
        wait_for(lambda: a.monitors().get("Virtual-2"), 10, "Virtual-2 on A's desktop")
        a.eval('hl.monitor({ output = "Virtual-2", inherit = true, leasable = true })')
        agent = self.start_agent(a)
        fd = self.granted(agent)
        b = self.spawn(self.compositor("B"))
        self.assertEqual(b.give_drm(fd), 0)
        os.close(fd)
        b.wait_ready()
        self.assert_shows(b, self.v2, "Virtual-2")
        lessees = self.master.lessees()

        # the configuration read again, as it was and saying something else of that output
        said = a.config.read_text()
        for text in (said, said.replace("1024x768@60", "800x600@60").replace("3000x0", "1000x0")):
            a.config.write_text(text)
            self.assertEqual(a.hyprctl("reload", as_json=False).strip(), "ok")
            for _ in range(10):
                self.assertFalse(select.select([agent.channel.sock], [], [], 0.1)[0], "the agent lost its lease")
                self.assertEqual(self.master.lessees(), lessees, "the lease went")
                self.assertEqual(a.monitors().get("Virtual-2"), False, "back on A's desktop")
        self.assert_shows(b, self.v2, "Virtual-2")

        # another rule for it, about something else, leaves it lent; one that takes it back does
        a.eval('hl.monitor({ output = "Virtual-2", position = "2000x0" })')
        time.sleep(0.5)
        self.assertEqual(self.master.lessees(), lessees, "a rule on its position took it back")
        a.eval('hl.monitor({ output = "Virtual-2", leasable = false })')
        kind, _ = agent.next_event()
        self.assertEqual(kind, AgentChannel.FINISHED)
        self.assertEqual(b.revoke_drm(), 0)
        self.assert_shows(a, self.v2, "Virtual-2")
        # and from then on it is the configuration's again
        self.assertEqual(a.hyprctl("reload", as_json=False).strip(), "ok")
        time.sleep(0.5)
        self.assertTrue(a.monitors().get("Virtual-2"), "taken back, it was lent again")
        where = {m["name"]: (m["width"], m["height"], m["x"], m["y"]) for m in a.hyprctl("monitors", "all")}
        self.assertEqual(where["Virtual-2"], (800, 600, 1000, 0))

    def test_an_output_the_configuration_lends_is_the_configurations(self):
        """`leasable` in the configuration, then no more: a reload takes the output back."""
        a = self.start_a()
        a.config.write_text(a.config.read_text().replace(A_CONFIG, ""))
        self.assertEqual(a.hyprctl("reload", as_json=False).strip(), "ok")
        self.assert_shows(a, self.v2, "Virtual-2")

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

    def test_what_a_lessee_leaves_on_a_screen_goes_with_its_lease(self):
        """A lessee can show any framebuffer of the card, A's too, and that one does not go away
        with its file. (With Hyprseat's daemon a lessee that tries is killed; the picture is there
        by then: test_daemon.)"""
        a = self.start_a()
        agent = self.start_agent(a)
        theirs = self.master.scanout(self.v1)

        def show(lease):
            self.assertEqual(drm.show(lease, self.v2, theirs), 0)
            self.assertEqual(self.master.scanout(self.v2), theirs)

        # it goes by itself
        lease = self.granted(agent)
        show(lease)
        os.close(lease)
        self.dark("after its lessee")
        self.assertEqual(agent.next_event()[0], AgentChannel.FINISHED)

        # the agent asked for it again; now it is there still when A revokes its lease
        lease = self.granted(agent)
        show(lease)
        agent.kill(signal.SIGKILL)
        wait_for(lambda: self.master.lessees() == [], 10, "A to revoke the lease of a dead client")
        self.dark("after its lease")
        os.close(lease)

        # what others left there while A was away, as the console does across a VT switch
        show(self.master.fd)
        self.assertEqual(a.supervisor.request(Supervisor.RESUMED), 0)
        self.dark("as A comes back")
        self.assert_shows(a, self.v1, "Virtual-1")

    def test_a_lessees_picture_that_takes_its_time_holds_nobody_up(self):
        """A flip waits for what is drawn in it, and the lease can end meanwhile. Here it waits for the
        next frame, on a screen whose frames last two seconds."""
        a = self.start_a()
        agent = self.start_agent(a)
        theirs = self.master.scanout(self.v1)
        lease = self.granted(agent)
        self.addCleanup(os.close, lease)
        self.assertEqual(drm.show(lease, self.v2, theirs, clock=545), 0)
        self.assertEqual(drm.flip(lease, self.v2, theirs), 0)
        self.assertEqual(drm.flip(lease, self.v2, theirs), -errno.EBUSY, "the first waits")
        agent.kill(signal.SIGKILL)
        slowest, end = 0, time.monotonic() + 3
        while time.monotonic() < end:
            asked = time.monotonic()
            self.assertIsNotNone(a.hyprctl("version"))
            slowest = max(slowest, time.monotonic() - asked)
        self.assertLess(slowest, 1, "seconds that A's desktop stood still")
        self.assertEqual(self.master.lessees(), [])
        self.dark("once the flip is over")

    def test_a_lives_when_the_kernel_refuses_it_a_lease(self):
        """As it does while A is on another VT, and a seat starts or its user signs out."""
        a = self.start_a()
        self.master.away()
        agent = self.start_agent(a)
        self.assertEqual(agent.next_event(), (AgentChannel.DENIED, -1))
        self.back(a)
        agent.request()
        os.close(self.granted(agent))
        self.assertTrue(a.alive())

    def test_a_screen_lent_while_a_is_away_is_leased_once_it_is_back(self):
        """On another VT A cannot turn a screen off, and one that is lit is not leased: it goes off as A comes
        back (Hyprland 0017). What is lent and taken back meanwhile is A's as before."""
        a = self.spawn(self.compositor("A"))
        fd = os.dup(self.master.fd)
        self.assertEqual(a.give_drm(fd), 0)
        os.close(fd)
        a.wait_ready()

        def lend(yes):
            a.eval(f'hl.monitor({{ output = "Virtual-2", inherit = true, leasable = {str(yes).lower()} }})')
            wait_for(lambda: a.monitors().get("Virtual-2") is not yes, 10, f"A to {'let go of' if yes else 'take back'} Virtual-2")

        self.assert_shows(a, self.v2, "Virtual-2")
        self.master.away()
        lend(True)
        lend(False)
        self.back(a)
        self.assert_shows(a, self.v2, "Virtual-2")

        self.master.away()
        lend(True)
        agent = self.start_agent(a)
        self.assertEqual(agent.next_event(), (AgentChannel.DENIED, -1))
        self.back(a)
        self.dark("as A comes back")
        os.close(self.granted(agent))
        self.assertTrue(a.alive())

    def test_a_screen_whose_picture_is_gone_does_not_end_a(self):
        """On another VT the kernel refuses A everything: a screen it lends stays lit, and its buffers are
        gone. A frame refused on the other screen is tried again with that one's state too, which says
        how large its picture is (Aquamarine 0017)."""
        # both screens draw all the time, whether something changed or not
        a = self.spawn(self.compositor("A", "hl.config({ debug = { vfr = false, damage_tracking = 0 } })\n"))
        fd = os.dup(self.master.fd)
        self.assertEqual(a.give_drm(fd), 0)
        os.close(fd)
        a.wait_ready()
        self.assert_shows(a, self.v2, "Virtual-2")
        self.master.away()
        time.sleep(0.2)  # a frame of each is refused
        for lent in (True, False, True):
            a.eval(f'hl.monitor({{ output = "Virtual-2", inherit = true, leasable = {str(lent).lower()} }})')
            wait_for(lambda: a.monitors().get("Virtual-2") is not lent, 10, f"Virtual-2 {'lent' if lent else 'taken back'}")
        # frames go through again on the other one, and then no more
        self.master.back()
        before = self.master.scanout(self.v1)
        wait_for(lambda: self.master.scanout(self.v1) != before, 10, "A to draw on Virtual-1")
        self.master.away()
        time.sleep(0.5)
        self.assertTrue(a.alive(), f"A died:\n{a.tail()}")
        self.back(a)
        self.dark("as A comes back")

    def test_a_lease_that_ends_while_a_is_away_ends_as_it_comes_back(self):
        """On another VT A is told nothing of its lessees, and may not revoke a lease."""
        a = self.start_a()
        agent = self.start_agent(a)
        theirs = self.master.scanout(self.v1)

        # its lessee goes, and its screen shows A's picture
        lease = self.granted(agent)
        self.assertEqual(drm.show(lease, self.v2, theirs), 0)
        self.master.away()
        os.close(lease)
        with self.assertRaises(TimeoutError):
            agent.next_event(1)
        self.back(a)
        self.dark("as A comes back")
        self.assertEqual(agent.next_event()[0], AgentChannel.FINISHED)

        # A ends the lease, its lessee still there
        lease = self.granted(agent)
        self.addCleanup(os.close, lease)
        self.assertEqual(drm.show(lease, self.v2, theirs), 0)
        self.master.away()
        agent.kill(signal.SIGKILL)
        time.sleep(1)
        self.back(a)
        wait_for(lambda: self.master.lessees() == [], 5, "A to revoke the lease of a dead client")
        self.dark("after its lease")
        # and it is there for the next one
        os.close(self.granted(self.start_agent(a)))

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
class AnyCrtc(Lent):
    """A card whose CRTCs can drive any of its connectors, as real ones do."""

    CARD = "hyprseat-test2"

    def setUp(self):
        super().setUp()
        self.v2, self.v1 = self.v1, self.v2  # the seat's comes first, and so does its CRTC

    def assert_shows(self, comp, pipe, name):
        """The CRTC it shows it with."""
        wait_for(lambda: comp.monitors().get(name), 10, f"{comp.name} to show {name}")

        def crtc():
            now = self.master.crtc_of(pipe)
            return now if now and self.master.lit(now) else None
        return wait_for(crtc, 10, f"a signal on {name}")

    def test_a_lease_keeps_its_crtc_while_its_screen_is_off(self):
        if not self.master.any_crtc():
            self.skipTest("each connector of the second test card has one CRTC (sudo tests/e2e/vkms.sh down, and up)")
        a, _, b = self.chain()
        seats = self.assert_shows(b, self.v2, self.v2.name)
        # the seat's monitor is switched off, and then A's goes and comes back
        self.plug(self.v2, False)
        wait_for(lambda: self.v2.name not in b.monitors(), 10, "B to lose its screen")
        self.plug(self.v1, False)
        wait_for(lambda: self.v1.name not in a.monitors(), 10, "A to lose its screen")
        self.plug(self.v1, True)
        self.assertNotEqual(self.assert_shows(a, self.v1, self.v1.name), seats, "A took the seat's CRTC")
        self.plug(self.v2, True)
        self.assertEqual(self.assert_shows(b, self.v2, self.v2.name), seats)
        self.assertNotEqual(self.assert_shows(a, self.v1, self.v1.name), seats)
        self.assertEqual(len(self.master.lessees()), 1)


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


class StandIn:
    """A compositor of one card, as far as the lease agent can tell: a real one gives some orders of
    events only by chance. What this one offers, refuses and grants, and when, is the test's to say."""

    DISPLAY, CARD = 1, 1  # an object, and the name of the only global

    def __init__(self, workdir):
        self.runtime = Path(workdir)
        self.listening = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.listening.settimeout(10)
        self.listening.bind(str(self.runtime / self.wayland_display()))
        self.listening.listen()
        self.agent = self.device = None
        self.screens = {}  # the connectors offered, by object

    @staticmethod
    def wayland_display():
        return "wayland-0"

    def close(self):
        for s in (self.listening, self.agent):
            if s:
                s.close()

    def event(self, obj, event, *args, fd=None):
        body = b""
        for a in args:
            if isinstance(a, str):
                a = a.encode() + b"\0"
                body += struct.pack("=I", len(a)) + a + b"\0" * (-len(a) % 4)
            else:
                body += struct.pack("=I", a)
        message = struct.pack("=II", obj, (8 + len(body)) << 16 | event) + body
        socket.send_fds(self.agent, [message], [] if fd is None else [fd])

    def request(self):
        """The agent's next one: the object it is for, which it is, what it says."""
        obj, size = struct.unpack("=II", self.read(8))
        return obj, size & 0xFFFF, self.read((size >> 16) - 8)

    def read(self, size):
        data = b""
        while len(data) < size:
            more = self.agent.recv(size - len(data))
            if not more:
                raise EOFError("the agent left")
            data += more
        return data

    def welcome(self, *screens):
        """The agent connects, and is offered `screens`."""
        self.agent, _ = self.listening.accept()
        self.agent.settimeout(10)
        while not self.device:
            obj, what, said = self.request()
            if (obj, what) == (self.DISPLAY, 0):  # sync
                self.event(*struct.unpack("=I", said), 0, 0)
            elif (obj, what) == (self.DISPLAY, 1):  # get_registry
                self.event(*struct.unpack("=I", said), 0, self.CARD, "wp_drm_lease_device_v1", 1)
            else:  # bind: its last word is the new object
                self.device, = struct.unpack("=I", said[-4:])
        with open("/dev/null") as card:  # any device: the agent only looks at its number
            self.event(self.device, 0, fd=card.fileno())
        self.offer(*screens)

    def offer(self, *screens):
        for name in screens:
            obj = 0xFF000000 + len(self.screens)  # where a compositor's own objects begin
            self.screens[obj] = name
            self.event(self.device, 1, obj)
            self.event(obj, 0, name)
            self.event(obj, 2, len(self.screens))
            self.event(obj, 3)
        self.event(self.device, 2)

    def asked(self):
        """The agent asks for a lease: the lease, and the screens it is of. (Meanwhile it gives back
        what it needs no more.)"""
        ask, screens = None, []
        while True:
            obj, what, said = self.request()
            if (obj, what) == (self.device, 0):  # create_lease_request
                ask, = struct.unpack("=I", said)
            elif (obj, what) == (ask, 0):  # request_connector
                screens.append(self.screens[struct.unpack("=I", said)[0]])
            elif (obj, what) == (ask, 1):  # submit
                return struct.unpack("=I", said)[0], screens

    def grant(self, lease):
        with open("/dev/null") as fd:
            self.event(lease, 0, fd=fd.fileno())

    def refuse(self, lease):
        self.event(lease, 1)


@unittest.skipUnless(harness.AGENT, "lease agent not built")
class AgentAlone(unittest.TestCase):
    """The agent with a stand-in for the compositor: needs no card."""

    def refused_once(self, *wanted):
        """The agent of a seat on `wanted`, which was refused its first screen and is asking again for
        it; the compositor, the agent and the lease."""
        workdir = harness.workdir(self.id())
        self.addCleanup(harness.cleanup, workdir, KEEP)
        compositor = StandIn(workdir)
        self.addCleanup(compositor.close)
        agent = Agent(workdir, compositor, *wanted)
        self.addCleanup(agent.stop)
        agent.start()
        agent.request()
        compositor.welcome(wanted[0])
        lease, screens = compositor.asked()
        self.assertEqual(screens, [wanted[0]])
        compositor.refuse(lease)
        self.assertEqual(agent.next_event()[0], AgentChannel.DENIED)
        lease, screens = compositor.asked()  # by itself, a second later
        self.assertEqual(screens, [wanted[0]])
        return compositor, agent, lease

    def granted(self, agent):
        kind, fd = agent.next_event()
        self.assertEqual(kind, AgentChannel.GRANTED, f"agent:\n{agent.tail()}")
        os.close(fd)

    def assert_rests(self, agent, seconds):
        def used():
            stat = Path(f"/proc/{agent.proc.pid}/stat").read_text().rsplit(")", 1)[1].split()
            return (int(stat[11]) + int(stat[12])) / os.sysconf("SC_CLK_TCK")

        before = used()
        time.sleep(seconds)
        self.assertLess(used() - before, seconds / 10, "it has nothing to do, and keeps a processor busy")

    def test_rests_when_a_screen_not_its_seats_is_offered_as_it_asks_again(self):
        compositor, agent, lease = self.refused_once("TV-1")
        compositor.offer("TV-2")
        self.assert_rests(agent, 1)
        compositor.grant(lease)
        self.granted(agent)
        self.assert_rests(agent, 1)

    def test_asks_for_both_when_its_other_screen_is_offered_as_it_asks_again(self):
        compositor, agent, lease = self.refused_once("TV-1", "TV-2")
        compositor.offer("TV-2")
        compositor.grant(lease)  # too late: it gave this one back, to have both in one
        lease, screens = compositor.asked()
        self.assertEqual(screens, ["TV-1", "TV-2"])
        compositor.grant(lease)
        self.granted(agent)
        self.assert_rests(agent, 1)


if __name__ == "__main__":
    unittest.main()
