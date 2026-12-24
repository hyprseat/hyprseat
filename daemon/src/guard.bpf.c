// SPDX-License-Identifier: BSD-3-Clause OR GPL-2.0-only
//
// What a DRM lease does not keep apart: loaded into the kernel by guard.rs, which says the rest.
//
// A seat's compositor drives its screens through a lease of the main desktop's graphics card, and to
// the kernel whoever holds a lease is a master of the card. The kernel keeps a lease to its own
// connectors, CRTCs and planes, but a framebuffer is nobody's, so its holder could
//  - ask for any framebuffer (GETFB, GETFB2) and get a handle to its pixels, to read and to write:
//    the main desktop's and the other seats', what is on their screens;
//  - show one on its own screen, by its number;
//  - open the buffers other programs named the old way (GEM_OPEN);
//  - with NVIDIA's driver, take the whole card over (GRANT_PERMISSIONS), which turns every screen off.
// Nothing a seat runs does any of these. All but the second are refused; who does the second is
// killed, for the kernel has no place to refuse it at, and the daemon is told whose lease it was.
// Only for the leases the daemon names: a headset on the main desktop has one too, and with NVIDIA's
// driver needs the last of these.
#include <linux/types.h>
#include <linux/bpf.h>
#include <bpf/bpf_helpers.h>
#include <bpf/bpf_tracing.h>
#include <bpf/bpf_core_read.h>

#define EACCES 13
#define ENOSPC 28
#define EALREADY 114
#define SIGKILL 9
#define DRM_MAJOR 226

// Requests of a DRM device by number: the kernel goes by it alone, whatever the rest of the command
#define NR(cmd) ((cmd) & 0xff)
#define GEM_OPEN 0x0b
#define NVIDIA_GRANT_PERMISSIONS 0x52
#define NVIDIA_REVOKE_PERMISSIONS 0x53
#define GETFB 0xad
#define RMFB 0xaf
#define GETFB2 0xce
#define CLOSEFB 0xd0
// Ours, which no driver has: the daemon names a lease (guard.rs)
#define NAME 0xff

// The little of the kernel's structures this reads; where each field is, the running kernel says
#define KERNEL __attribute__((preserve_access_index))
struct list_head { struct list_head *next; } KERNEL;
struct inode { __u32 i_rdev; } KERNEL;
struct file { void *private_data; struct inode *f_inode; } KERNEL;
struct drm_driver { char *name; } KERNEL;
struct drm_device { const struct drm_driver *driver; } KERNEL;
struct drm_minor { struct drm_device *dev; } KERNEL;
struct drm_master { struct drm_master *lessor; } KERNEL;
struct drm_file {
	struct drm_master *master;
	struct drm_minor *minor;
	struct list_head fbs;
} KERNEL;
struct drm_framebuffer { struct list_head filp_head; } KERNEL;

// The seats' leases, by the kernel's address of each: whose it is, as the daemon named it, and
// whether the daemon was told of it. Lease in guard.rs
struct lease { __u32 leader, told; };
struct {
	__uint(type, BPF_MAP_TYPE_HASH);
	__uint(map_flags, BPF_F_NO_PREALLOC);
	__uint(max_entries, 8192);
	__type(key, __u64);
	__type(value, struct lease);
} leases SEC(".maps");

// Who is giving a framebuffer back: that one looks it up too, and is no use of it
struct {
	__uint(type, BPF_MAP_TYPE_TASK_STORAGE);
	__uint(map_flags, BPF_F_NO_PREALLOC);
	__type(key, int);
	__type(value, int);
} releasing SEC(".maps");

// What the daemon is told: Told in guard.rs
struct told { __u32 leader, uid, pid; };
struct {
	__uint(type, BPF_MAP_TYPE_RINGBUF);
	__uint(max_entries, 4096);
} tell SEC(".maps");

// The seat's lease a file of the card is of, or nothing
static __always_inline struct lease *lease_of(struct drm_file *priv)
{
	__u64 key = (__u64)BPF_CORE_READ(priv, master);

	return bpf_map_lookup_elem(&leases, &key);
}

static __always_inline int is_nvidia(struct drm_file *priv)
{
	static const char nvidia[] = "nvidia-drm";
	char name[sizeof(nvidia)] = {};

	bpf_probe_read_kernel_str(name, sizeof(name), BPF_CORE_READ(priv, minor, dev, driver, name));
	return !bpf_strncmp(name, sizeof(name), nvidia);
}

static __always_inline int ask(struct file *file, unsigned int cmd, unsigned long arg)
{
	struct drm_file *priv;
	int *mark;

	if (file->f_inode->i_rdev >> 20 != DRM_MAJOR)
		return 0;
	priv = file->private_data;
	if (NR(cmd) == NAME) {
		struct drm_master *master = BPF_CORE_READ(priv, master);
		__u64 key = (__u64)master;
		struct lease new = { .leader = arg };

		if ((__u32)bpf_get_current_uid_gid() || !master || !BPF_CORE_READ(master, lessor))
			return 0;
		return bpf_map_update_elem(&leases, &key, &new, BPF_ANY) ? -ENOSPC : -EALREADY;
	}
	if (!lease_of(priv))
		return 0;
	switch (NR(cmd)) {
	case GETFB:
	case GETFB2:
	case GEM_OPEN:
		return -EACCES;
	case NVIDIA_GRANT_PERMISSIONS:
	case NVIDIA_REVOKE_PERMISSIONS:
		return is_nvidia(priv) ? -EACCES : 0;
	}
	mark = bpf_task_storage_get(&releasing, bpf_get_current_task_btf(), 0, BPF_LOCAL_STORAGE_GET_F_CREATE);
	if (mark)
		*mark = NR(cmd) == RMFB || NR(cmd) == CLOSEFB;
	return 0;
}

// The kernel stops asking at the first program that refuses. While one daemon follows another there
// are two guards, the newer asked first: it alone hears a lease's name, and the older one finds it in
// the map they share (KEPT in guard.rs).
SEC("lsm/file_ioctl")
int BPF_PROG(guard_ask, struct file *file, unsigned int cmd, unsigned long arg, int ret)
{
	return ret ? ret : ask(file, cmd, arg);
}

SEC("lsm/file_ioctl_compat")
int BPF_PROG(guard_ask_compat, struct file *file, unsigned int cmd, unsigned long arg, int ret)
{
	return ret ? ret : ask(file, cmd, arg);
}

// The lease ends: whatever has its address next is another one
SEC("fentry/drm_lease_destroy")
int BPF_PROG(guard_end, struct drm_master *master)
{
	__u64 key = (__u64)master;

	bpf_map_delete_elem(&leases, &key);
	return 0;
}

// One step along the framebuffers made through a file, looking for the one at `own`
struct search { struct list_head *head, *at, *own; int found, over; };

static long step(__u32 i, struct search *s)
{
	struct list_head *at = s->at, *next;

	s->found = at == s->own;
	s->over = s->found || at == s->head;
	if (s->over)
		return 1;
	next = BPF_CORE_READ(at, next);
	// another thread of the same program took this one off the list meanwhile
	if (!next || next == at)
		return 1;
	s->at = next;
	return 0;
}

// Here the kernel has looked up the framebuffer a request puts on a screen, whichever request it
// is, and goes on with what it found: nobody can change it any more. (What the kernel's own file of
// framebuffers looks up may not pass here, inlined by its compiler: that is asking for one, above,
// giving one back and saying what changed in it.)
SEC("fexit/drm_framebuffer_lookup")
int BPF_PROG(guard_use, void *dev, struct drm_file *priv, __u32 id, struct drm_framebuffer *fb)
{
	struct search s = {};
	struct lease *lease;
	struct told *t;
	int *mark, i;

	if (!priv || !fb)
		return 0;
	lease = lease_of(priv);
	if (!lease)
		return 0;
	mark = bpf_task_storage_get(&releasing, bpf_get_current_task_btf(), 0, 0);
	if (mark && *mark)
		return 0;
	s.head = (void *)priv + bpf_core_field_offset(struct drm_file, fbs);
	s.own = (void *)fb + bpf_core_field_offset(struct drm_framebuffer, filp_head);
	for (i = 0; i < 8 && !s.over; i++) {
		s.at = BPF_CORE_READ(priv, fbs.next);
		bpf_loop(1 << 16, step, &s, 0);
	}
	if (s.found)
		return 0;
	bpf_send_signal(SIGKILL);
	// once for a lease: one request can name a framebuffer hundreds of times, and what there is to
	// tell of another seat must find room
	if (lease->told)
		return 0;
	t = bpf_ringbuf_reserve(&tell, sizeof(*t), 0);
	if (!t)
		return 0;
	lease->told = 1;
	t->leader = lease->leader;
	t->uid = bpf_get_current_uid_gid();
	t->pid = bpf_get_current_pid_tgid() >> 32;
	bpf_ringbuf_submit(t, 0);
	return 0;
}

// The kernel takes such a program only under the GPL, which this file may also be used under
char _license[] SEC("license") = "Dual BSD/GPL";
