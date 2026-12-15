# hyprseat-lease-agent (spike)
PROTO   := $(shell pkg-config --variable=pkgdatadir wayland-protocols)/staging/drm-lease/drm-lease-v1.xml
BUILD   ?= build
CFLAGS  ?= -O2 -g
CFLAGS  += -std=c11 -Wall -Wextra -Werror -Wno-unused-parameter -I$(BUILD)
LDLIBS  := $(shell pkg-config --libs wayland-client)

$(BUILD)/hyprseat-lease-agent: lease-agent.c $(BUILD)/drm-lease-v1-protocol.c $(BUILD)/drm-lease-v1-client-protocol.h
	$(CC) $(CFLAGS) -o $@ lease-agent.c $(BUILD)/drm-lease-v1-protocol.c $(LDLIBS)

$(BUILD)/drm-lease-v1-client-protocol.h: $(PROTO) | $(BUILD)
	wayland-scanner client-header $< $@

$(BUILD)/drm-lease-v1-protocol.c: $(PROTO) | $(BUILD)
	wayland-scanner private-code $< $@

$(BUILD):
	mkdir -p $@

clean:
	rm -f $(BUILD)/hyprseat-lease-agent $(BUILD)/drm-lease-v1-*

.PHONY: clean
