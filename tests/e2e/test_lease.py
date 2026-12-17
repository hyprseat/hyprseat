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


if __name__ == "__main__":
    unittest.main()
