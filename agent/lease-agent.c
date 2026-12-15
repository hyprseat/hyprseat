// hyprseat-lease-agent: runs inside the primary seat's Wayland session and leases a seat's outputs
// through wp_drm_lease_v1 on behalf of a supervisor.
//
// The supervisor owns the policy. Over an inherited SOCK_SEQPACKET socket (HYPRSEAT_AGENT_FD) it
// sends REQUEST / RELEASE; the agent answers GRANTED (with the lease fd), FINISHED, DENIED.
// While a lease is wanted, the agent (re)requests it by itself, so a re-offered output, or one whose
// lease ended with its user, is picked up again without the supervisor polling.
//
// A seat may have several outputs: one lease holds those of them offered now. When another one is
// offered, the agent gives the lease back and asks for all of them in a new one; when one goes
// away, the compositor ends the lease and the agent asks again for those left. The supervisor sees
// FINISHED, then GRANTED with the new lease.
//
// Message: 8 bytes, native endianness: u32 magic "HSAG", u32 type.

#define _GNU_SOURCE
#include <errno.h>
#include <poll.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>
#include <wayland-client.h>

#include "drm-lease-v1-client-protocol.h"

#define AGENT_MAGIC 0x47415348u /* "HSAG" */
#define MAX_TARGETS 16
// after a lease ends, how long offers may take to settle before asking again: the compositor
// offers the connectors a lease gave back one by one, and asking at the first one would lease
// that one alone, then again for the others
#define SETTLE_MS 400

enum {
    MSG_REQUEST  = 0x01,
    MSG_RELEASE  = 0x02,
    MSG_GRANTED  = 0x81,
    MSG_FINISHED = 0x82,
    MSG_DENIED   = 0x83,
};

struct message {
    uint32_t magic;
    uint32_t type;
};

struct connector {
    struct wp_drm_lease_connector_v1* obj;
    struct wp_drm_lease_device_v1*    device;
    char*                             name;
    bool                              done;
    bool                              withdrawn;
    struct connector*                 next;
};

static struct {
    const char*             targets[MAX_TARGETS];
    int                     ntargets;
    bool                    held[MAX_TARGETS]; // in the current lease
    int                     control;
    struct wl_display*      display;
    struct connector*       connectors;
    struct wp_drm_lease_v1* lease;
    bool                    wanted;
    bool                    granted;
    int64_t                 settle_until; // ms, CLOCK_MONOTONIC; 0: not settling
} agent = {.control = -1};

static int64_t now_ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

__attribute__((format(printf, 1, 2))) static void say(const char* fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    fprintf(stderr, "lease-agent: ");
    vfprintf(stderr, fmt, ap);
    fputc('\n', stderr);
    va_end(ap);
}

static void send_message(uint32_t type, int fd) {
    struct message msg = {.magic = AGENT_MAGIC, .type = type};
    struct iovec   iov = {.iov_base = &msg, .iov_len = sizeof(msg)};
    union {
        char           buf[CMSG_SPACE(sizeof(int))];
        struct cmsghdr align;
    } control;
    struct msghdr mh = {.msg_iov = &iov, .msg_iovlen = 1};

    if (fd >= 0) {
        memset(&control, 0, sizeof(control));
        mh.msg_control       = control.buf;
        mh.msg_controllen    = sizeof(control.buf);
        struct cmsghdr* cmsg = CMSG_FIRSTHDR(&mh);
        cmsg->cmsg_level     = SOL_SOCKET;
        cmsg->cmsg_type      = SCM_RIGHTS;
        cmsg->cmsg_len       = CMSG_LEN(sizeof(int));
        memcpy(CMSG_DATA(cmsg), &fd, sizeof(int));
    }

    if (sendmsg(agent.control, &mh, MSG_NOSIGNAL) != sizeof(msg)) {
        say("supervisor gone (%s)", strerror(errno));
        exit(1);
    }
}

// ---------------------------------------------------------------- lease

static void try_lease(void);

static void lease_fd(void* data, struct wp_drm_lease_v1* lease, int32_t fd) {
    say("lease granted");
    agent.granted = true;
    send_message(MSG_GRANTED, fd);
    close(fd);
}

static void lease_finished(void* data, struct wp_drm_lease_v1* lease) {
    say("lease finished");
    wp_drm_lease_v1_destroy(lease);
    agent.lease = NULL;
    // a lease that never produced an fd was refused
    const bool was_granted = agent.granted;
    send_message(was_granted ? MSG_FINISHED : MSG_DENIED, -1);
    agent.granted = false;
    memset(agent.held, 0, sizeof(agent.held));
    // its user went away, one of its outputs did, or the compositor revoked it: ask again for what
    // is offered once the offers settle. A refusal is not retried until a connector is offered anew.
    if (was_granted)
        agent.settle_until = now_ms() + SETTLE_MS;
}

static const struct wp_drm_lease_v1_listener lease_listener = {
    .lease_fd = lease_fd,
    .finished = lease_finished,
};

static struct connector* offered(const char* name) {
    for (struct connector* c = agent.connectors; c; c = c->next) {
        if (c->done && !c->withdrawn && c->name && strcmp(c->name, name) == 0)
            return c;
    }
    return NULL;
}

static void release_lease(void) {
    if (!agent.lease)
        return;

    wp_drm_lease_v1_destroy(agent.lease); // revokes it
    agent.lease = NULL;
    if (agent.granted)
        send_message(MSG_FINISHED, -1);
    agent.granted = false;
    memset(agent.held, 0, sizeof(agent.held));
}

static void try_lease(void) {
    if (!agent.wanted) {
        agent.settle_until = 0;
        return;
    }

    if (agent.lease) {
        // another of the seat's outputs is offered: give the lease back, ask for all of them
        for (int i = 0; i < agent.ntargets; i++) {
            if (!agent.held[i] && offered(agent.targets[i])) {
                say("%s offered: leasing again", agent.targets[i]);
                release_lease();
                agent.settle_until = now_ms() + SETTLE_MS;
                return;
            }
        }
        return;
    }
    if (agent.settle_until && now_ms() < agent.settle_until)
        return; // asked once the offers settle
    agent.settle_until = 0;

    // one lease is on one device: the first offered output's
    struct wp_drm_lease_device_v1*  device = NULL;
    struct wp_drm_lease_request_v1* req    = NULL;
    for (int i = 0; i < agent.ntargets; i++) {
        struct connector* c = offered(agent.targets[i]);
        if (!c || (device && c->device != device))
            continue;
        if (!req) {
            device = c->device;
            req    = wp_drm_lease_device_v1_create_lease_request(device);
        }
        wp_drm_lease_request_v1_request_connector(req, c->obj);
        agent.held[i] = true;
        say("requesting %s", c->name);
    }
    if (!req)
        return; // asked again once one is offered

    agent.lease = wp_drm_lease_request_v1_submit(req);
    wp_drm_lease_v1_add_listener(agent.lease, &lease_listener, NULL);
}

// ---------------------------------------------------------------- connectors

static void connector_name(void* data, struct wp_drm_lease_connector_v1* obj, const char* name) {
    struct connector* c = data;
    free(c->name);
    c->name = strdup(name);
}

static void connector_description(void* data, struct wp_drm_lease_connector_v1* obj, const char* description) {}
static void connector_id(void* data, struct wp_drm_lease_connector_v1* obj, uint32_t id) {}

static void connector_done(void* data, struct wp_drm_lease_connector_v1* obj) {
    ((struct connector*)data)->done = true;
}

static void connector_withdrawn(void* data, struct wp_drm_lease_connector_v1* obj) {
    struct connector* c = data;
    c->withdrawn        = true;
    say("%s withdrawn", c->name ? c->name : "connector");
}

static const struct wp_drm_lease_connector_v1_listener connector_listener = {
    .name         = connector_name,
    .description  = connector_description,
    .connector_id = connector_id,
    .done         = connector_done,
    .withdrawn    = connector_withdrawn,
};

static void prune_withdrawn(void) {
    for (struct connector **pc = &agent.connectors, *c; (c = *pc);) {
        if (!c->withdrawn) {
            pc = &c->next;
            continue;
        }
        *pc = c->next;
        wp_drm_lease_connector_v1_destroy(c->obj);
        free(c->name);
        free(c);
    }
}

// ---------------------------------------------------------------- device

static void device_drm_fd(void* data, struct wp_drm_lease_device_v1* dev, int32_t fd) {
    close(fd); // not needed: the supervisor only gets the lease
}

static void device_connector(void* data, struct wp_drm_lease_device_v1* dev, struct wp_drm_lease_connector_v1* obj) {
    struct connector* c = calloc(1, sizeof(*c));
    if (!c)
        abort();
    c->obj           = obj;
    c->device        = dev;
    c->next          = agent.connectors;
    agent.connectors = c;
    wp_drm_lease_connector_v1_add_listener(obj, &connector_listener, c);
}

static void device_done(void* data, struct wp_drm_lease_device_v1* dev) {
    prune_withdrawn();
    try_lease();
}

static void device_released(void* data, struct wp_drm_lease_device_v1* dev) {}

static const struct wp_drm_lease_device_v1_listener device_listener = {
    .drm_fd    = device_drm_fd,
    .connector = device_connector,
    .done      = device_done,
    .released  = device_released,
};

static void registry_global(void* data, struct wl_registry* registry, uint32_t name, const char* iface, uint32_t version) {
    if (strcmp(iface, wp_drm_lease_device_v1_interface.name) != 0)
        return;

    struct wp_drm_lease_device_v1* dev = wl_registry_bind(registry, name, &wp_drm_lease_device_v1_interface, 1);
    wp_drm_lease_device_v1_add_listener(dev, &device_listener, NULL);
}

static void registry_global_remove(void* data, struct wl_registry* registry, uint32_t name) {}

static const struct wl_registry_listener registry_listener = {
    .global        = registry_global,
    .global_remove = registry_global_remove,
};

// ---------------------------------------------------------------- supervisor

static void handle_control(void) {
    struct message msg;
    ssize_t        n = recv(agent.control, &msg, sizeof(msg), 0);
    if (n < 0 && (errno == EINTR || errno == EAGAIN))
        return;
    if (n <= 0) {
        say("supervisor closed the channel");
        exit(0); // our lease dies with us
    }
    if (n != sizeof(msg) || msg.magic != AGENT_MAGIC) {
        say("malformed supervisor message");
        exit(1);
    }

    switch (msg.type) {
        case MSG_REQUEST:
            agent.wanted = true;
            try_lease();
            if (!agent.lease)
                say("none of the outputs offered yet, waiting");
            break;
        case MSG_RELEASE:
            agent.wanted = false;
            release_lease();
            break;
        default: say("unknown supervisor message %u", msg.type); exit(1);
    }
}

int main(int argc, char** argv) {
    if (argc < 2 || argc - 1 > MAX_TARGETS) {
        fprintf(stderr, "usage: %s <connector>...   (at most %d; HYPRSEAT_AGENT_FD: supervisor socket)\n", argv[0],
                MAX_TARGETS);
        return 2;
    }

    const char* fdenv = getenv("HYPRSEAT_AGENT_FD");
    char*       end   = NULL;
    long        fd    = fdenv ? strtol(fdenv, &end, 10) : -1;
    if (!fdenv || *end || fd < 3) {
        fprintf(stderr, "lease-agent: HYPRSEAT_AGENT_FD must name an inherited socket\n");
        return 2;
    }

    for (int i = 1; i < argc; i++)
        agent.targets[agent.ntargets++] = argv[i];
    agent.control = (int)fd;
    unsetenv("HYPRSEAT_AGENT_FD");

    agent.display = wl_display_connect(NULL);
    if (!agent.display) {
        say("cannot connect to the Wayland display");
        return 1;
    }

    struct wl_registry* registry = wl_display_get_registry(agent.display);
    wl_registry_add_listener(registry, &registry_listener, NULL);
    wl_display_roundtrip(agent.display);
    say("ready, %d output(s), first %s", agent.ntargets, agent.targets[0]);

    struct pollfd fds[2] = {
        {.fd = wl_display_get_fd(agent.display), .events = POLLIN},
        {.fd = agent.control, .events = POLLIN},
    };

    for (;;) {
        while (wl_display_prepare_read(agent.display) != 0)
            wl_display_dispatch_pending(agent.display);

        if (wl_display_flush(agent.display) < 0 && errno != EAGAIN) {
            wl_display_cancel_read(agent.display);
            say("lost the compositor");
            return 1;
        }

        int timeout = -1;
        if (agent.settle_until) {
            int64_t left = agent.settle_until - now_ms();
            timeout      = left > 0 ? (int)left : 0;
        }
        if (poll(fds, 2, timeout) < 0) {
            wl_display_cancel_read(agent.display);
            if (errno == EINTR)
                continue;
            return 1;
        }

        if (fds[0].revents & POLLIN) {
            if (wl_display_read_events(agent.display) < 0) {
                say("lost the compositor");
                return 1;
            }
        } else {
            wl_display_cancel_read(agent.display);
            if (fds[0].revents & (POLLERR | POLLHUP)) {
                say("lost the compositor");
                return 1;
            }
        }

        if (wl_display_dispatch_pending(agent.display) < 0) {
            say("lost the compositor");
            return 1;
        }

        if (fds[1].revents & (POLLIN | POLLHUP | POLLERR))
            handle_control();

        if (agent.settle_until && now_ms() >= agent.settle_until)
            try_lease();

        wl_display_flush(agent.display);
    }
}
