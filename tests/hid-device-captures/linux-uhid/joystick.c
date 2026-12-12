/* Private Linux guest fixture. No arbitrary descriptors, reports or device arguments. */
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/input.h>
#include <linux/uhid.h>
#include <poll.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/sysmacros.h>
#include <time.h>
#include <unistd.h>

/* Original OpenSimGear Pico W debug descriptor, five Joystick top-level collections. */
static const uint8_t descriptor[] = {
    0x05, 0x01, 0x09, 0x04, 0xa1, 0x01, 0x85, 0x01, 0x05, 0x09, 0x19, 0x01,
    0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x03, 0x81, 0x02,
    0x75, 0x01, 0x95, 0x05, 0x81, 0x03, 0xc0, 0x05, 0x01, 0x09, 0x04, 0xa1,
    0x01, 0x85, 0x02, 0x05, 0x01, 0x15, 0x00, 0x27, 0xff, 0xff, 0x00, 0x00,
    0x35, 0x00, 0x45, 0x00, 0x65, 0x00, 0x75, 0x10, 0x95, 0x01, 0x09, 0x30,
    0x81, 0x02, 0x09, 0x31, 0x81, 0x02, 0x09, 0x32, 0x81, 0x02, 0xc0, 0x05,
    0x01, 0x09, 0x04, 0xa1, 0x01, 0x85, 0x03, 0x05, 0x01, 0x15, 0x00, 0x27,
    0xff, 0xff, 0x00, 0x00, 0x35, 0x00, 0x45, 0x00, 0x65, 0x00, 0x75, 0x10,
    0x95, 0x01, 0x09, 0x30, 0x81, 0x02, 0xc0, 0x05, 0x01, 0x09, 0x04, 0xa1,
    0x01, 0x85, 0x04, 0x05, 0x09, 0x19, 0x01, 0x29, 0x10, 0x15, 0x00, 0x25,
    0x01, 0x75, 0x01, 0x95, 0x10, 0x81, 0x02, 0xc0, 0x05, 0x01, 0x09, 0x04,
    0xa1, 0x01, 0x85, 0x05, 0x05, 0x09, 0x19, 0x01, 0x29, 0x01, 0x15, 0x00,
    0x25, 0x01, 0x75, 0x01, 0x95, 0x01, 0x81, 0x02, 0x75, 0x01, 0x95, 0x07,
    0x81, 0x03, 0xc0,
};
static const unsigned lengths[] = {0, 2, 7, 3, 3, 2};
static uint8_t current[6][7] = {{0}, {1}, {2}, {3}, {4}, {5}};
static volatile sig_atomic_t stopped;
static void stop(int unused) { (void)unused; stopped = 1; }
static int64_t now_ms(void) {
    struct timespec t;
    if (clock_gettime(CLOCK_MONOTONIC, &t) < 0) exit(3);
    return (int64_t)t.tv_sec * 1000 + t.tv_nsec / 1000000;
}
static void emit(int fd, const struct uhid_event *ev) {
    ssize_t n;
    do { n = write(fd, ev, sizeof(*ev)); } while (n < 0 && errno == EINTR);
    if (n != (ssize_t)sizeof(*ev)) { perror("write uhid"); exit(4); }
}
static void send_input(int fd, unsigned id) {
    struct uhid_event ev = {.type = UHID_INPUT2};
    ev.u.input2.size = lengths[id];
    memcpy(ev.u.input2.data, current[id], lengths[id]);
    emit(fd, &ev);
}
int main(void) {
    char host[256] = {0};
    struct stat guard, dev;
    const char *detach = getenv("OSG_HID_DISCONNECT");
    if (gethostname(host, sizeof(host)) || strcmp(host, "lima-osghid") ||
        lstat(".dedicated-test-guest", &guard) ||
        !detach || geteuid() == 0 || guard.st_uid != getuid() ||
        !S_ISREG(guard.st_mode) || (guard.st_mode & 0002)) {
        fputs("Requires marked, dedicated joystick test guest.\n", stderr);
        return 2;
    }
    int fd = open("/dev/uhid", O_RDWR | O_CLOEXEC | O_NOFOLLOW);
    if (fd < 0 || fstat(fd, &dev) || !S_ISCHR(dev.st_mode) || major(dev.st_rdev) != 10) {
        perror("open /dev/uhid");
        return 2;
    }
    struct sigaction action = {.sa_handler = stop};
    sigaction(SIGTERM, &action, NULL);
    sigaction(SIGINT, &action, NULL);
    sigaction(SIGHUP, &action, NULL);
    struct uhid_event create = {.type = UHID_CREATE2};
    strcpy((char *)create.u.create2.name, "OSG H9 isolated joystick");
    strcpy((char *)create.u.create2.phys, "osg-test/h9");
    strcpy((char *)create.u.create2.uniq, "osg-h9-joystick-only");
    create.u.create2.bus = BUS_VIRTUAL;
    create.u.create2.vendor = 0x1209;
    create.u.create2.product = 0x0909;
    create.u.create2.version = 1;
    create.u.create2.rd_size = sizeof(descriptor);
    memcpy(create.u.create2.rd_data, descriptor, sizeof(descriptor));
    emit(fd, &create);
    struct pollfd p = {.fd = fd, .events = POLLIN};
    const int64_t deadline = now_ms() + 240000;
    int64_t next = now_ms();
    int started = 0;
    unsigned packets = 0, gets = 0, opens = 0, closes = 0, writes = 0;
    const uint8_t order[] = {1,2,3,4,5,1,2,3,4,5};
    while (!stopped && now_ms() < deadline) {
        if (access(detach, F_OK) == 0) { stopped = 1; break; }
        int64_t remaining = next - now_ms();
        int rc = poll(&p, 1, remaining > 0 ? (int)remaining : 0);
        if (rc < 0 && errno == EINTR) continue;
        if (rc < 0 || (p.revents & (POLLERR | POLLHUP | POLLNVAL))) break;
        if (p.revents & POLLIN) {
            struct uhid_event ev = {0}, answer = {0};
            ssize_t n = read(fd, &ev, sizeof(ev));
            if (n < 0 && errno == EINTR) continue;
            if (n < (ssize_t)sizeof(ev.type)) break;
            switch (ev.type) {
                case UHID_START:
                    started = 1;
                    printf("Ready, descriptorBytes=%zu\n", sizeof(descriptor)); fflush(stdout);
                    break;
                case UHID_OPEN: ++opens; break;
                case UHID_CLOSE: ++closes; break;
                case UHID_GET_REPORT: {
                    unsigned id = ev.u.get_report.rnum;
                    answer.type = UHID_GET_REPORT_REPLY;
                    answer.u.get_report_reply.id = ev.u.get_report.id;
                    if (ev.u.get_report.rtype == UHID_INPUT_REPORT && id >= 1 && id <= 5) {
                        answer.u.get_report_reply.size = lengths[id];
                        memcpy(answer.u.get_report_reply.data, current[id], lengths[id]);
                        ++gets;
                    } else answer.u.get_report_reply.err = EOPNOTSUPP;
                    emit(fd, &answer);
                    break;
                }
                case UHID_SET_REPORT:
                    answer.type = UHID_SET_REPORT_REPLY;
                    answer.u.set_report_reply.id = ev.u.set_report.id;
                    answer.u.set_report_reply.err = EOPNOTSUPP;
                    emit(fd, &answer);
                    ++writes;
                    break;
                case UHID_OUTPUT: ++writes; break;
                default: break;
            }
        }
        if (now_ms() >= next) {
            if (started) {
                unsigned step = packets % sizeof(order);
                unsigned id = order[step];
                if (id == 1) current[1][1] = step < 5;
                if (id == 2) current[2][1] = current[2][2] = step < 5 ? 255 : 0;
                send_input(fd, id);
                ++packets;
            }
            next = now_ms() + 30;
        }
    }
    if (started) {
        current[1][1] = current[2][1] = current[2][2] = 0;
        for (unsigned id = 1; id <= 5; id++) send_input(fd, id);
    }
    struct uhid_event end = {.type = UHID_DESTROY};
    emit(fd, &end);
    close(fd);
    printf("reports=%u inputGets=%u opens=%u closes=%u unexpectedWrites=%u\n",
           packets, gets, opens, closes, writes);
    return stopped && started && packets && !writes ? 0 : 1;
}
