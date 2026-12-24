"""Minimal libdrm bindings (ctypes) for the end-to-end tests: be the DRM master of the test
device, create and revoke leases, and observe what is being scanned out."""

import contextlib
import ctypes
import ctypes.util
import fcntl
import mmap
import os
import threading
import time
from dataclasses import dataclass

_lib = ctypes.CDLL(ctypes.util.find_library("drm") or "libdrm.so.2", use_errno=True)

_u32p = ctypes.POINTER(ctypes.c_uint32)

DRM_MODE_CONNECTED = 1
DRM_MODE_CONNECTOR_VIRTUAL = 15
DRM_MODE_OBJECT_PLANE = 0xEEEEEEEE
PLANE_TYPE_PRIMARY = 1
DRM_CLIENT_CAP_UNIVERSAL_PLANES = 2
SET_MASTER, DROP_MASTER = 0x641E, 0x641F
DRM_CLIENT_CAP_ATOMIC = 3


class _Res(ctypes.Structure):
    _fields_ = [
        ("count_fbs", ctypes.c_int), ("fbs", _u32p),
        ("count_crtcs", ctypes.c_int), ("crtcs", _u32p),
        ("count_connectors", ctypes.c_int), ("connectors", _u32p),
        ("count_encoders", ctypes.c_int), ("encoders", _u32p),
        ("min_width", ctypes.c_uint32), ("max_width", ctypes.c_uint32),
        ("min_height", ctypes.c_uint32), ("max_height", ctypes.c_uint32),
    ]


class _Connector(ctypes.Structure):
    _fields_ = [
        ("connector_id", ctypes.c_uint32), ("encoder_id", ctypes.c_uint32),
        ("connector_type", ctypes.c_uint32), ("connector_type_id", ctypes.c_uint32),
        ("connection", ctypes.c_int), ("mmWidth", ctypes.c_uint32), ("mmHeight", ctypes.c_uint32),
        ("subpixel", ctypes.c_int), ("count_modes", ctypes.c_int), ("modes", ctypes.c_void_p),
        ("count_props", ctypes.c_int), ("props", _u32p), ("prop_values", ctypes.POINTER(ctypes.c_uint64)),
        ("count_encoders", ctypes.c_int), ("encoders", _u32p),
    ]


class _Encoder(ctypes.Structure):
    _fields_ = [
        ("encoder_id", ctypes.c_uint32), ("encoder_type", ctypes.c_uint32), ("crtc_id", ctypes.c_uint32),
        ("possible_crtcs", ctypes.c_uint32), ("possible_clones", ctypes.c_uint32),
    ]


class _PlaneRes(ctypes.Structure):
    _fields_ = [("count_planes", ctypes.c_uint32), ("planes", _u32p)]


class _Plane(ctypes.Structure):
    _fields_ = [
        ("count_formats", ctypes.c_uint32), ("formats", _u32p), ("plane_id", ctypes.c_uint32),
        ("crtc_id", ctypes.c_uint32), ("fb_id", ctypes.c_uint32),
        ("crtc_x", ctypes.c_uint32), ("crtc_y", ctypes.c_uint32), ("x", ctypes.c_uint32), ("y", ctypes.c_uint32),
        ("possible_crtcs", ctypes.c_uint32), ("gamma_size", ctypes.c_uint32),
    ]


class _Mode(ctypes.Structure):
    _fields_ = [
        ("clock", ctypes.c_uint32), ("timings", ctypes.c_uint16 * 10), ("vrefresh", ctypes.c_uint32),
        ("flags", ctypes.c_uint32), ("type", ctypes.c_uint32), ("name", ctypes.c_char * 32),
    ]


class _Crtc(ctypes.Structure):
    _fields_ = [
        ("crtc_id", ctypes.c_uint32), ("buffer_id", ctypes.c_uint32), ("x", ctypes.c_uint32), ("y", ctypes.c_uint32),
        ("width", ctypes.c_uint32), ("height", ctypes.c_uint32), ("mode_valid", ctypes.c_int), ("mode", _Mode),
        ("gamma_size", ctypes.c_int),
    ]


class _ObjectProps(ctypes.Structure):
    _fields_ = [("count_props", ctypes.c_uint32), ("props", _u32p), ("prop_values", ctypes.POINTER(ctypes.c_uint64))]


class _Property(ctypes.Structure):
    _fields_ = [("prop_id", ctypes.c_uint32), ("flags", ctypes.c_uint32), ("name", ctypes.c_char * 32)]


class _LesseeList(ctypes.Structure):
    _fields_ = [("count", ctypes.c_uint32)]  # followed by count u32 lessee ids


def _sig(name, restype, *argtypes):
    fn = getattr(_lib, name)
    fn.restype, fn.argtypes = restype, list(argtypes)
    return fn


_getResources = _sig("drmModeGetResources", ctypes.POINTER(_Res), ctypes.c_int)
_freeResources = _sig("drmModeFreeResources", None, ctypes.POINTER(_Res))
_getConnector = _sig("drmModeGetConnector", ctypes.POINTER(_Connector), ctypes.c_int, ctypes.c_uint32)
_freeConnector = _sig("drmModeFreeConnector", None, ctypes.POINTER(_Connector))
_getEncoder = _sig("drmModeGetEncoder", ctypes.POINTER(_Encoder), ctypes.c_int, ctypes.c_uint32)
_freeEncoder = _sig("drmModeFreeEncoder", None, ctypes.POINTER(_Encoder))
_getPlaneResources = _sig("drmModeGetPlaneResources", ctypes.POINTER(_PlaneRes), ctypes.c_int)
_freePlaneResources = _sig("drmModeFreePlaneResources", None, ctypes.POINTER(_PlaneRes))
_getPlane = _sig("drmModeGetPlane", ctypes.POINTER(_Plane), ctypes.c_int, ctypes.c_uint32)
_freePlane = _sig("drmModeFreePlane", None, ctypes.POINTER(_Plane))
_getProps = _sig("drmModeObjectGetProperties", ctypes.POINTER(_ObjectProps), ctypes.c_int, ctypes.c_uint32, ctypes.c_uint32)
_freeProps = _sig("drmModeFreeObjectProperties", None, ctypes.POINTER(_ObjectProps))
_getProperty = _sig("drmModeGetProperty", ctypes.POINTER(_Property), ctypes.c_int, ctypes.c_uint32)
_freeProperty = _sig("drmModeFreeProperty", None, ctypes.POINTER(_Property))
_setClientCap = _sig("drmSetClientCap", ctypes.c_int, ctypes.c_int, ctypes.c_uint64, ctypes.c_uint64)
_isMaster = _sig("drmIsMaster", ctypes.c_int, ctypes.c_int)
_createLease = _sig("drmModeCreateLease", ctypes.c_int, ctypes.c_int, _u32p, ctypes.c_int, ctypes.c_int, _u32p)
_revokeLease = _sig("drmModeRevokeLease", ctypes.c_int, ctypes.c_int, ctypes.c_uint32)
_listLessees = _sig("drmModeListLessees", ctypes.POINTER(_LesseeList), ctypes.c_int)
_free = _sig("drmFree", None, ctypes.c_void_p)
_setCrtc = _sig("drmModeSetCrtc", ctypes.c_int, ctypes.c_int, ctypes.c_uint32, ctypes.c_uint32, ctypes.c_uint32, ctypes.c_uint32,
                _u32p, ctypes.c_int, ctypes.c_void_p)
_getFB2 = _sig("drmModeGetFB2", ctypes.c_void_p, ctypes.c_int, ctypes.c_uint32)
_getCrtc = _sig("drmModeGetCrtc", ctypes.POINTER(_Crtc), ctypes.c_int, ctypes.c_uint32)
_freeCrtc = _sig("drmModeFreeCrtc", None, ctypes.POINTER(_Crtc))
_pageFlip = _sig("drmModePageFlip", ctypes.c_int, ctypes.c_int, ctypes.c_uint32, ctypes.c_uint32, ctypes.c_uint32, ctypes.c_void_p)
_setPlane = _sig("drmModeSetPlane", ctypes.c_int, ctypes.c_int, *[ctypes.c_uint32] * 4, *[ctypes.c_int32] * 2, *[ctypes.c_uint32] * 6)
_atomicAlloc = _sig("drmModeAtomicAlloc", ctypes.c_void_p)
_atomicAdd = _sig("drmModeAtomicAddProperty", ctypes.c_int, ctypes.c_void_p, ctypes.c_uint32, ctypes.c_uint32, ctypes.c_uint64)
_atomicCommit = _sig("drmModeAtomicCommit", ctypes.c_int, ctypes.c_int, ctypes.c_void_p, ctypes.c_uint32, ctypes.c_void_p)
_atomicFree = _sig("drmModeAtomicFree", None, ctypes.c_void_p)
_dropMaster = _sig("drmDropMaster", ctypes.c_int, ctypes.c_int)
_setMaster = _sig("drmSetMaster", ctypes.c_int, ctypes.c_int)


def _plane_property(fd, plane, name):
    """A plane's property by its name: (its number, its value now), or (None, None)."""
    props = _getProps(fd, plane, DRM_MODE_OBJECT_PLANE)
    try:
        for i in range(props.contents.count_props):
            prop = _getProperty(fd, props.contents.props[i])
            try:
                if prop.contents.name == name.encode():
                    return prop.contents.prop_id, props.contents.prop_values[i]
            finally:
                _freeProperty(prop)
    finally:
        _freeProps(props)
    return None, None


@dataclass(frozen=True)
class Pipe:
    """One display path: a connector with the CRTC and primary plane that drive it."""

    name: str
    connector: int
    crtc: int
    plane: int

    @property
    def objects(self):
        return [self.connector, self.crtc, self.plane]


class Master:
    """The DRM master of the test device (first opener), as the primary seat's compositor is."""

    def __init__(self, path):
        # udev applies the node's mode before its ACL at every event of the device (a compositor
        # letting it go makes one): a moment without access
        for attempt in range(20):
            try:
                self.fd = os.open(path, os.O_RDWR | os.O_CLOEXEC)
                break
            except PermissionError:
                if attempt == 19:
                    raise
                time.sleep(0.1)
        if not _isMaster(self.fd):
            os.close(self.fd)
            raise RuntimeError(f"{path}: not DRM master (is another process using it?)")
        _setClientCap(self.fd, DRM_CLIENT_CAP_UNIVERSAL_PLANES, 1)
        self.blank()

    def blank(self):
        """Turns every pipe off. When its last client goes away the kernel puts the fbdev console
        back on all of them, so a framebuffer seen later would prove nothing."""
        for pipe in self.pipes():
            ret = _setCrtc(self.fd, pipe.crtc, 0, 0, 0, None, 0, None)
            if ret < 0:
                raise OSError(-ret, f"drmModeSetCrtc({pipe.crtc}, off)")

    def turn_off(self, pipe):
        """One pipe off, as its lessor may (what the primary session does to a leased CRTC the
        console left driving one of its own connectors)."""
        ret = _setCrtc(self.fd, pipe.crtc, 0, 0, 0, None, 0, None)
        if ret < 0:
            raise OSError(-ret, f"drmModeSetCrtc({pipe.crtc}, off)")

    def away(self):
        """What a VT switch does to the primary seat's compositor: not the card's master until `back`."""
        if _dropMaster(self.fd) != 0:
            raise OSError(ctypes.get_errno(), "drmDropMaster")

    def back(self):
        if _setMaster(self.fd) != 0:
            raise OSError(ctypes.get_errno(), "drmSetMaster")

    def close(self):
        if self.fd >= 0:
            os.close(self.fd)
            self.fd = -1

    def pipes(self):
        """Connected connectors, each with a CRTC and primary plane that can drive it, no two the same."""
        res = _getResources(self.fd)
        planes = _getPlaneResources(self.fd)
        if not res or not planes:
            raise OSError(ctypes.get_errno(), "drmModeGetResources")
        try:
            crtcs = [res.contents.crtcs[i] for i in range(res.contents.count_crtcs)]
            primaries = {}
            for i in range(planes.contents.count_planes):
                pid = planes.contents.planes[i]
                plane = _getPlane(self.fd, pid)
                possible = plane.contents.possible_crtcs
                _freePlane(plane)
                if _plane_property(self.fd, pid, "type")[1] == PLANE_TYPE_PRIMARY:
                    for idx in range(len(crtcs)):
                        if possible & (1 << idx):
                            primaries.setdefault(idx, pid)

            result, used = [], set()
            for i in range(res.contents.count_connectors):
                conn = _getConnector(self.fd, res.contents.connectors[i])
                c = conn.contents
                try:
                    if c.connection != DRM_MODE_CONNECTED or c.count_encoders < 1:
                        continue
                    enc = _getEncoder(self.fd, c.encoders[0])
                    possible = enc.contents.possible_crtcs
                    _freeEncoder(enc)
                    idx = next(k for k in range(len(crtcs)) if possible & (1 << k) and k not in used)
                    used.add(idx)
                    kind = "Virtual" if c.connector_type == DRM_MODE_CONNECTOR_VIRTUAL else f"type{c.connector_type}"
                    result.append(Pipe(f"{kind}-{c.connector_type_id}", c.connector_id, crtcs[idx], primaries[idx]))
                finally:
                    _freeConnector(conn)
            return sorted(result, key=lambda p: p.name)
        finally:
            _freePlaneResources(planes)
            _freeResources(res)

    def lease(self, objects):
        """Returns (lease fd, lessee id)."""
        arr = (ctypes.c_uint32 * len(objects))(*objects)
        lessee = ctypes.c_uint32(0)
        fd = _createLease(self.fd, arr, len(objects), os.O_CLOEXEC, ctypes.byref(lessee))
        if fd < 0:
            raise OSError(-fd, f"drmModeCreateLease({objects})")
        return fd, lessee.value

    def revoke(self, lessee):
        ret = _revokeLease(self.fd, lessee)
        if ret < 0:
            raise OSError(-ret, f"drmModeRevokeLease({lessee})")

    def lessees(self):
        lst = _listLessees(self.fd)
        if not lst:
            raise OSError(ctypes.get_errno(), "drmModeListLessees")
        try:
            count = lst.contents.count
            ids = ctypes.cast(ctypes.addressof(lst.contents) + ctypes.sizeof(ctypes.c_uint32), _u32p)
            return [ids[i] for i in range(count)]
        finally:
            _free(lst)

    def scanout(self, pipe):
        """Framebuffer on the pipe's primary plane (0 when it shows nothing)."""
        plane = _getPlane(self.fd, pipe.plane)
        try:
            return plane.contents.fb_id if plane.contents.crtc_id == pipe.crtc else 0
        finally:
            _freePlane(plane)

    def lit(self, crtc):
        """Whether the CRTC has a mode: the monitor on it a signal, with a picture or black."""
        now = _getCrtc(self.fd, crtc)
        try:
            return bool(now.contents.mode_valid)
        finally:
            _freeCrtc(now)

    def any_crtc(self):
        """Whether every CRTC of the card can drive every connector."""
        res = _getResources(self.fd)
        encoders = [_getEncoder(self.fd, res.contents.encoders[i]) for i in range(res.contents.count_encoders)]
        every = (1 << res.contents.count_crtcs) - 1
        _freeResources(res)
        try:
            return all(e.contents.possible_crtcs == every for e in encoders)
        finally:
            for e in encoders:
                _freeEncoder(e)

    def crtc_of(self, pipe):
        """The CRTC that drives the pipe's connector now, 0 for none: another than the pipe's too, on a
        card where any can."""
        conn = _getConnector(self.fd, pipe.connector)
        encoder = conn.contents.encoder_id
        _freeConnector(conn)
        if not encoder:
            return 0
        enc = _getEncoder(self.fd, encoder)
        try:
            return enc.contents.crtc_id
        finally:
            _freeEncoder(enc)


@contextlib.contextmanager
def keeps_its_signal(master, pipe):
    """That the pipe's monitor has a signal all the while. Without one, for a few hundredths of a second
    too, a monitor goes dark for seconds, or looks for another input."""
    dark, over = [], threading.Event()

    def look():
        while not over.wait(0.002):
            if not master.lit(pipe.crtc):
                dark.append(time.monotonic())

    looking = threading.Thread(target=look, daemon=True)
    looking.start()
    try:
        yield
    finally:
        over.set()
        looking.join()
    if dark:
        raise AssertionError(f"{pipe.name} had no signal for {(dark[-1] - dark[0]) * 1000:.0f} ms")


class Elsewhere:
    """Another session is in front (a console switch): logind takes the card from the compositor whose
    `master` it was, and this session's has it, until `leave`. For root."""

    def __init__(self, path, master):
        self.master = master
        fcntl.ioctl(master.fd, DROP_MASTER)
        self.fd = os.open(path, os.O_RDWR | os.O_CLOEXEC)
        if not _isMaster(self.fd):
            self.leave()
            raise RuntimeError(f"{path}: another process is its DRM master now")

    def look(self):
        """It looks at the card's connectors, as every compositor does at a hotplug: only so does VKMS learn
        what is plugged in (other cards do in their interrupt)."""
        res = _getResources(self.fd)
        for i in range(res.contents.count_connectors):
            _freeConnector(_getConnector(self.fd, res.contents.connectors[i]))
        _freeResources(res)

    def leave(self):
        fcntl.ioctl(self.fd, DROP_MASTER)
        fcntl.ioctl(self.master.fd, SET_MASTER)
        os.close(self.fd)


def held_lease(pid):
    """A copy of the lease that the process `pid` drives its screens through; for root."""
    process = os.pidfd_open(pid)
    try:
        for fd in os.listdir(f"/proc/{pid}/fd"):
            if not os.readlink(f"/proc/{pid}/fd/{fd}").startswith("/dev/dri/card"):
                continue
            copy = ctypes.CDLL(None).syscall(438, process, int(fd), 0)  # pidfd_getfd
            if copy >= 0 and _isMaster(copy):  # not the card itself, opened for its buffers
                return copy
            if copy >= 0:
                os.close(copy)
    finally:
        os.close(process)
    return None


def framebuffers(fd):
    """The card's framebuffers that `fd` gets hold of, by asking for each number."""
    found = []
    for i in range(1, 1024):
        fb = _getFB2(fd, i)
        if fb:
            found.append(i)
            _free(fb)
    return found


def _request(number):
    """A request of the card's, by its number, that takes and gives 128 bytes."""
    return 3 << 30 | 128 << 16 | ord("d") << 8 | number


def asked(fd, request):
    """What the kernel answers `fd` to a request, by its number, with nothing in it: an errno, or 0.
    Not for a card in use: some drivers do as they are asked all the same."""
    nothing = ctypes.create_string_buffer(128)
    ask = ctypes.CDLL(None, use_errno=True).ioctl
    return ctypes.get_errno() if ask(fd, ctypes.c_ulong(_request(request)), nothing) else 0


def asked_by_32_bits(fd, request):
    """The same as a 32-bit program asks it: by another door of the kernel's, which a 64-bit one can
    take too. A kernel without that one ends who tries (SIGSEGV)."""
    # push rbx; mov eax, 54 (ioctl); mov ebx, edi; mov ecx, esi; xor edx, edx; int 0x80; cdqe; pop rbx; ret
    code = bytes.fromhex("53 b8 36000000 89fb 89f1 31d2 cd80 4898 5b c3")
    door = mmap.mmap(-1, mmap.PAGESIZE, prot=mmap.PROT_READ | mmap.PROT_WRITE | mmap.PROT_EXEC)
    door.write(code)
    at = ctypes.addressof(ctypes.c_char.from_buffer(door))
    ask = ctypes.CFUNCTYPE(ctypes.c_long, ctypes.c_uint, ctypes.c_uint)(at)
    return -ask(fd, _request(request))


def show(fd, pipe, fb, clock=None):
    """Puts framebuffer `fb` on the pipe's screen, in its first mode (its pixel clock `clock` kHz
    instead: a slow one makes frames that last); what the kernel answers."""
    conn = _getConnector(fd, pipe.connector)
    try:
        mode = _Mode.from_buffer_copy(ctypes.string_at(conn.contents.modes, ctypes.sizeof(_Mode)))
    finally:
        _freeConnector(conn)
    mode.clock = clock or mode.clock
    return _setCrtc(fd, pipe.crtc, fb, 0, 0, (ctypes.c_uint32 * 1)(pipe.connector), 1, ctypes.byref(mode))


def flip(fd, pipe, fb):
    """Has framebuffer `fb` shown from the pipe's next frame on; what the kernel answers, at once."""
    return _pageFlip(fd, pipe.crtc, fb, 0, None)


def set_plane(fd, pipe, fb):
    """Shows the first 64 pixels by 64 of framebuffer `fb`, by the pipe's plane."""
    return _setPlane(fd, pipe.plane, pipe.crtc, fb, 0, 0, 0, 64, 64, 0, 0, 64 << 16, 64 << 16)


def commit(fd, pipe, fb):
    """Shows framebuffer `fb` by an atomic commit, in place of the one the pipe shows."""
    for cap in DRM_CLIENT_CAP_UNIVERSAL_PLANES, DRM_CLIENT_CAP_ATOMIC:
        _setClientCap(fd, cap, 1)
    request = _atomicAlloc()
    try:
        _atomicAdd(request, pipe.plane, _plane_property(fd, pipe.plane, "FB_ID")[0], fb)
        return _atomicCommit(fd, request, 0, None)
    finally:
        _atomicFree(request)


def find_test_card(name="hyprseat-test"):
    """/dev/dri/cardN of the VKMS test device (see vkms.sh), or None."""
    for bus in ("faux", "platform"):
        base = f"/sys/devices/{bus}/{name}/drm"
        if os.path.isdir(base):
            for entry in sorted(os.listdir(base)):
                if entry.startswith("card"):
                    return f"/dev/dri/{entry}"
    return None
