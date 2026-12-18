// SPDX-License-Identifier: AGPL-3.0-or-later
//
// omaflake Sound (plan B209): a CoreAudio AudioServerPlugIn with one device, output and microphone. What apps play on
// it goes to the Mac over the VM's vsock (port 47200, the runner's SoundBridge), where it is played with a small
// buffer – past Virtualization.framework's sound device, which reaches the Mac ~0.8 s late; the Mac's microphone comes
// back on the same connection (VZ's: ~130 ms).
//
// Objects: 1 the plug-in, 2 the device, 3 its output stream, 4 its input stream. 48 kHz, 2 channels, Float32
// interleaved.
// The IO thread only copies into a ring (as int16); a thread of its own connects and sends, one packet – the
// OmaflakeSoundPacket header and the frames – per IO cycle. The Mac answers the connection with the latency it adds
// (magic "Lamo", frames), which the device reports (kAudioDevicePropertyLatency).
// Microphone: while apps read input (ReadInput, within the last 0.5 s) the sender tells the Mac ("Iamo" with seq 1,
// later 0 – the runner records only then), and a reader thread puts the Mac's packets ("Mamo" + frames) into a ring
// that ReadInput takes from, `kInTarget` behind the newest.
// Without the Mac (an older omaflake, sound off) the device plays into nothing – omaflake makes it the default output
// only when the runner listens (omaflake-sound-default).

#include <CoreAudio/AudioServerPlugIn.h>
#include <mach/mach_time.h>
#include <pthread.h>
#include <stdatomic.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/vsock.h>
#include <mach/mach.h>
#include <mach/semaphore.h>
#include <unistd.h>
#include <fcntl.h>
#include <errno.h>

#define kPlugIn 1
#define kDevice 2
#define kStream 3
#define kInStream 4

#define kRate 48000.0
#define kChannels 2
#define kRingFrames 16384           // the zero time stamp period
#define kDeviceUID "org.omaflake.sound.device"
#define kModelUID "org.omaflake.sound.model"
#define kPort 47200                 // SoundBridge.port
#define kLatencyMagic 0x6f6d614c    // "Lamo"
#define kDefaultLatency 1440        // 30 ms until the Mac says
#define kRingSlots 64               // IO cycles in flight
#define kMaxFrames 4096
#define kInputMagic 0x6f6d6149      // "Iamo": guest → Mac, seq 1 input on, 0 off (frames 0)
#define kMicMagic 0x6f6d614d        // "Mamo": Mac → guest, microphone frames
#define kInCapacity 48000           // input ring, frames (1 s)
#define kInTarget 960               // 20 ms behind the newest: a Mac IO cycle (512 frames at 44.1 kHz) and one of the guest's
#define kInTargetMax 3840           // 80 ms: the Mac's microphone paused up to 57 ms in a VM under load (plan B209)
#define kInCalmFrames (48000 * 300) // 5 minutes without running empty before the ring gets 5 ms smaller

#pragma pack(push, 1)
typedef struct {
    uint32_t magic;       // 'omaS'
    uint32_t seq;
    uint64_t sampleTime;  // the device's sample time of the first frame
    uint64_t hostTime;    // guest mach time of that sample (from the zero time stamp)
    uint16_t frames;
    uint16_t channels;
} OmaflakeSoundPacket;
#pragma pack(pop)

static AudioServerPlugInHostRef gHost = NULL;
static pthread_mutex_t gLock = PTHREAD_MUTEX_INITIALIZER;
static UInt32 gRefCount = 0;
static UInt32 gIOCount = 0;
static Float64 gTicksPerFrame = 0;
static UInt64 gAnchorHostTime = 0;
static UInt64 gNumberTimeStamps = 0;
static _Atomic UInt32 gLatencyFrames = kDefaultLatency;   // what the Mac adds; reported to apps

// One IO cycle's frames, written by the IO thread, read by the sender (single producer, single consumer)
typedef struct {
    OmaflakeSoundPacket header;
    int16_t samples[kMaxFrames * kChannels];
} Slot;
static Slot gRing[kRingSlots];
static _Atomic uint64_t gRingWritten = 0, gRingSent = 0;
static uint32_t gSeq = 0;
static semaphore_t gWake;
static pthread_t gSender;
static _Atomic int gRunning = 0;     // IO running: the sender connects and sends

// The microphone: written by the reader thread, read by the IO thread (single producer, single consumer)
static float gIn[kInCapacity * kChannels];
static _Atomic uint64_t gInWritten = 0;
static uint64_t gInRead = 0;              // IO thread only
static int gInPlaying = 0;                // IO thread only
static double gInSmoothed = 0;            // IO thread only: the input ring's fill averaged over about a second
// IO thread only: how far behind the newest the microphone plays – kInTarget, grown by 10 ms each time the ring ran
// empty and packets came again within half a second, up to kInTargetMax; 5 ms smaller only after kInCalmFrames
// without (plan B209: shrinking after 30 s made it run empty again about twice a minute). The latency the device
// reports stays kInTarget.
static uint64_t gInTarget = kInTarget;
static uint64_t gInCalm = 0;              // frames played since gInTarget last changed
static int64_t gInEmptyFor = -1;          // frames of silence since the ring ran empty, -1 when it did not
static _Atomic uint64_t gLastInput = 0;   // mach time of the last ReadInput

// ---- helpers

static CFStringRef cfstr(const char *s) { return CFStringCreateWithCString(NULL, s, kCFStringEncodingUTF8); }

static AudioStreamBasicDescription format(void) {
    AudioStreamBasicDescription f = {0};
    f.mSampleRate = kRate;
    f.mFormatID = kAudioFormatLinearPCM;
    f.mFormatFlags = kAudioFormatFlagIsFloat | kAudioFormatFlagsNativeEndian | kAudioFormatFlagIsPacked;
    f.mBytesPerPacket = 4 * kChannels;
    f.mFramesPerPacket = 1;
    f.mBytesPerFrame = 4 * kChannels;
    f.mChannelsPerFrame = kChannels;
    f.mBitsPerChannel = 32;
    return f;
}

#define WRITE(type, value) do { \
    if (inDataSize < sizeof(type)) return kAudioHardwareBadPropertySizeError; \
    *(type *)outData = (value); *outDataSize = sizeof(type); return 0; } while (0)

// ---- COM

static HRESULT QueryInterface(void *, REFIID, LPVOID *);
static ULONG AddRef(void *);
static ULONG Release(void *);
static OSStatus Initialize(AudioServerPlugInDriverRef, AudioServerPlugInHostRef);
static OSStatus CreateDevice(AudioServerPlugInDriverRef, CFDictionaryRef, const AudioServerPlugInClientInfo *, AudioObjectID *);
static OSStatus DestroyDevice(AudioServerPlugInDriverRef, AudioObjectID);
static OSStatus AddDeviceClient(AudioServerPlugInDriverRef, AudioObjectID, const AudioServerPlugInClientInfo *);
static OSStatus RemoveDeviceClient(AudioServerPlugInDriverRef, AudioObjectID, const AudioServerPlugInClientInfo *);
static OSStatus PerformDeviceConfigurationChange(AudioServerPlugInDriverRef, AudioObjectID, UInt64, void *);
static OSStatus AbortDeviceConfigurationChange(AudioServerPlugInDriverRef, AudioObjectID, UInt64, void *);
static Boolean HasProperty(AudioServerPlugInDriverRef, AudioObjectID, pid_t, const AudioObjectPropertyAddress *);
static OSStatus IsPropertySettable(AudioServerPlugInDriverRef, AudioObjectID, pid_t, const AudioObjectPropertyAddress *, Boolean *);
static OSStatus GetPropertyDataSize(AudioServerPlugInDriverRef, AudioObjectID, pid_t, const AudioObjectPropertyAddress *, UInt32, const void *, UInt32 *);
static OSStatus GetPropertyData(AudioServerPlugInDriverRef, AudioObjectID, pid_t, const AudioObjectPropertyAddress *, UInt32, const void *, UInt32, UInt32 *, void *);
static OSStatus SetPropertyData(AudioServerPlugInDriverRef, AudioObjectID, pid_t, const AudioObjectPropertyAddress *, UInt32, const void *, UInt32, const void *);
static OSStatus StartIO(AudioServerPlugInDriverRef, AudioObjectID, UInt32);
static OSStatus StopIO(AudioServerPlugInDriverRef, AudioObjectID, UInt32);
static OSStatus GetZeroTimeStamp(AudioServerPlugInDriverRef, AudioObjectID, UInt32, Float64 *, UInt64 *, UInt64 *);
static OSStatus WillDoIOOperation(AudioServerPlugInDriverRef, AudioObjectID, UInt32, UInt32, Boolean *, Boolean *);
static OSStatus BeginIOOperation(AudioServerPlugInDriverRef, AudioObjectID, UInt32, UInt32, UInt32, const AudioServerPlugInIOCycleInfo *);
static OSStatus DoIOOperation(AudioServerPlugInDriverRef, AudioObjectID, AudioObjectID, UInt32, UInt32, UInt32, const AudioServerPlugInIOCycleInfo *, void *, void *);
static OSStatus EndIOOperation(AudioServerPlugInDriverRef, AudioObjectID, UInt32, UInt32, UInt32, const AudioServerPlugInIOCycleInfo *);

static AudioServerPlugInDriverInterface gInterface = {
    NULL, QueryInterface, AddRef, Release, Initialize, CreateDevice, DestroyDevice, AddDeviceClient,
    RemoveDeviceClient, PerformDeviceConfigurationChange, AbortDeviceConfigurationChange, HasProperty,
    IsPropertySettable, GetPropertyDataSize, GetPropertyData, SetPropertyData, StartIO, StopIO, GetZeroTimeStamp,
    WillDoIOOperation, BeginIOOperation, DoIOOperation, EndIOOperation,
};
static AudioServerPlugInDriverInterface *gInterfacePtr = &gInterface;
static AudioServerPlugInDriverRef gDriver = &gInterfacePtr;

__attribute__((visibility("default")))
void *OmaflakeSound_Create(CFAllocatorRef allocator, CFUUIDRef type) {
    (void)allocator;
    if (!CFEqual(type, kAudioServerPlugInTypeUUID)) return NULL;
    return gDriver;
}

static HRESULT QueryInterface(void *driver, REFIID iid, LPVOID *out) {
    CFUUIDRef req = CFUUIDCreateFromUUIDBytes(NULL, iid);
    HRESULT r = E_NOINTERFACE;
    if (driver == gDriver && out &&
        (CFEqual(req, IUnknownUUID) || CFEqual(req, kAudioServerPlugInDriverInterfaceUUID))) {
        pthread_mutex_lock(&gLock); gRefCount++; pthread_mutex_unlock(&gLock);
        *out = gDriver; r = S_OK;
    }
    CFRelease(req);
    return r;
}
static ULONG AddRef(void *d) { (void)d; pthread_mutex_lock(&gLock); ULONG r = ++gRefCount; pthread_mutex_unlock(&gLock); return r; }
static ULONG Release(void *d) { (void)d; pthread_mutex_lock(&gLock); ULONG r = gRefCount ? --gRefCount : 0; pthread_mutex_unlock(&gLock); return r; }

static int Connect(void) {
    int fd = socket(AF_VSOCK, SOCK_STREAM, 0);
    if (fd < 0) return -1;
    struct sockaddr_vm a = {0};
    a.svm_len = sizeof a; a.svm_family = AF_VSOCK; a.svm_cid = VMADDR_CID_HOST; a.svm_port = kPort;
    if (connect(fd, (struct sockaddr *)&a, sizeof a) != 0) { close(fd); return -1; }
    int one = 1;
    setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &one, sizeof one);
    struct timeval t = {1, 0};
    setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &t, sizeof t);
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &t, sizeof t);
    uint32_t hello[2];
    if (recv(fd, hello, sizeof hello, MSG_WAITALL) == sizeof hello && hello[0] == kLatencyMagic && hello[1] < 48000)
        atomic_store(&gLatencyFrames, hello[1]);
    return fd;
}

static int SendAll(int fd, const void *p, size_t n) {
    const uint8_t *b = p;
    while (n > 0) {
        ssize_t w = send(fd, b, n, 0);
        if (w < 0 && errno == EINTR) continue;
        if (w <= 0) return -1;
        b += w; n -= (size_t)w;
    }
    return 0;
}

static int RecvAll(int fd, void *p, size_t n) {
    uint8_t *b = p;
    while (n > 0) {
        ssize_t r = recv(fd, b, n, 0);
        if (r < 0 && (errno == EINTR || errno == EAGAIN)) continue;   // EAGAIN: the receive timeout, nothing came
        if (r <= 0) return -1;
        b += r; n -= (size_t)r;
    }
    return 0;
}

// Reads the Mac's microphone packets into the input ring until the connection ends (fd is its own dup)
static void *Reader(void *arg) {
    int fd = (int)(intptr_t)arg;
    OmaflakeSoundPacket h;
    static int16_t samples[kMaxFrames * kChannels];
    while (RecvAll(fd, &h, sizeof h) == 0 && h.magic == kMicMagic && h.channels == kChannels && h.frames <= kMaxFrames) {
        if (RecvAll(fd, samples, (size_t)h.frames * kChannels * 2) != 0) break;
        uint64_t w = atomic_load(&gInWritten);
        for (UInt32 i = 0; i < (UInt32)h.frames * kChannels; i++)
            gIn[(w * kChannels + i) % (kInCapacity * kChannels)] = samples[i] / 32767.0f;
        atomic_store(&gInWritten, w + h.frames);
    }
    close(fd);
    return NULL;
}

// Ends a connection for both threads: the reader's dup sees the end too
static void Disconnect(int fd) { shutdown(fd, SHUT_RDWR); close(fd); }

static int InputWanted(void) {
    mach_timebase_info_data_t tb; mach_timebase_info(&tb);
    uint64_t last = atomic_load(&gLastInput);
    if (last == 0) return 0;
    uint64_t ns = (mach_absolute_time() - last) * tb.numer / tb.denom;
    return ns < 500000000ull;
}

// Connects while IO runs (again a second after a failure), sends what the IO thread put into the ring and tells the
// Mac when apps start and stop reading the microphone
static void *Sender(void *arg) {
    (void)arg;
    int fd = -1, inputOn = 0;
    for (;;) {
        mach_timespec_t wait = {0, 250000000};
        semaphore_timedwait(gWake, wait);
        if (!atomic_load(&gRunning)) {
            if (fd >= 0) { Disconnect(fd); fd = -1; }
            atomic_store(&gRingSent, atomic_load(&gRingWritten));
            continue;
        }
        if (fd < 0) {
            if ((fd = Connect()) < 0) { atomic_store(&gRingSent, atomic_load(&gRingWritten)); continue; }
            inputOn = 0;
            pthread_t reader;
            int rfd = dup(fd);
            if (rfd >= 0 && pthread_create(&reader, NULL, Reader, (void *)(intptr_t)rfd) == 0) pthread_detach(reader);
            else if (rfd >= 0) close(rfd);
        }
        int want = InputWanted();
        if (want != inputOn) {
            OmaflakeSoundPacket c = {kInputMagic, (uint32_t)want, 0, 0, 0, kChannels};
            if (SendAll(fd, &c, sizeof c) != 0) { Disconnect(fd); fd = -1; continue; }
            inputOn = want;
        }
        uint64_t written = atomic_load(&gRingWritten), sent = atomic_load(&gRingSent);
        if (written - sent > kRingSlots) sent = written - kRingSlots;   // overrun: drop the oldest
        while (sent < written) {
            Slot *slot = &gRing[sent % kRingSlots];
            size_t n = sizeof slot->header + (size_t)slot->header.frames * kChannels * 2;
            if (SendAll(fd, slot, n) != 0) { Disconnect(fd); fd = -1; sent = written; break; }
            sent++;
        }
        atomic_store(&gRingSent, sent);
    }
    return NULL;
}

static OSStatus Initialize(AudioServerPlugInDriverRef d, AudioServerPlugInHostRef host) {
    (void)d;
    gHost = host;
    mach_timebase_info_data_t tb; mach_timebase_info(&tb);
    Float64 hostClockFrequency = (Float64)tb.denom / (Float64)tb.numer * 1e9;
    gTicksPerFrame = hostClockFrequency / kRate;
    semaphore_create(mach_task_self(), &gWake, SYNC_POLICY_FIFO, 0);
    pthread_create(&gSender, NULL, Sender, NULL);
    return 0;
}
static OSStatus CreateDevice(AudioServerPlugInDriverRef d, CFDictionaryRef desc, const AudioServerPlugInClientInfo *c, AudioObjectID *o) { (void)d; (void)desc; (void)c; (void)o; return kAudioHardwareUnsupportedOperationError; }
static OSStatus DestroyDevice(AudioServerPlugInDriverRef d, AudioObjectID o) { (void)d; (void)o; return kAudioHardwareUnsupportedOperationError; }
static OSStatus AddDeviceClient(AudioServerPlugInDriverRef d, AudioObjectID o, const AudioServerPlugInClientInfo *c) { (void)d; (void)o; (void)c; return 0; }
static OSStatus RemoveDeviceClient(AudioServerPlugInDriverRef d, AudioObjectID o, const AudioServerPlugInClientInfo *c) { (void)d; (void)o; (void)c; return 0; }
static OSStatus PerformDeviceConfigurationChange(AudioServerPlugInDriverRef d, AudioObjectID o, UInt64 a, void *i) { (void)d; (void)o; (void)a; (void)i; return 0; }
static OSStatus AbortDeviceConfigurationChange(AudioServerPlugInDriverRef d, AudioObjectID o, UInt64 a, void *i) { (void)d; (void)o; (void)a; (void)i; return 0; }

// ---- properties

static Boolean HasProperty(AudioServerPlugInDriverRef d, AudioObjectID obj, pid_t pid, const AudioObjectPropertyAddress *a) {
    UInt32 size = 0;
    return GetPropertyDataSize(d, obj, pid, a, 0, NULL, &size) == 0;
}

static OSStatus IsPropertySettable(AudioServerPlugInDriverRef d, AudioObjectID obj, pid_t pid, const AudioObjectPropertyAddress *a, Boolean *out) {
    (void)d; (void)pid;
    UInt32 size = 0;
    if (GetPropertyDataSize(d, obj, pid, a, 0, NULL, &size) != 0) return kAudioHardwareUnknownPropertyError;
    *out = (obj == kDevice && a->mSelector == kAudioDevicePropertyNominalSampleRate) ||
           ((obj == kStream || obj == kInStream) && (a->mSelector == kAudioStreamPropertyVirtualFormat || a->mSelector == kAudioStreamPropertyPhysicalFormat));
    return 0;
}

static OSStatus GetPropertyDataSize(AudioServerPlugInDriverRef d, AudioObjectID obj, pid_t pid, const AudioObjectPropertyAddress *a, UInt32 qs, const void *q, UInt32 *out) {
    char buf[256]; UInt32 got = 0;
    OSStatus e = GetPropertyData(d, obj, pid, a, qs, q, sizeof buf, &got, buf);
    if (e == 0) {
        // CF objects were created for nothing
        if (got == sizeof(CFStringRef) && (a->mSelector == kAudioObjectPropertyName || a->mSelector == kAudioObjectPropertyManufacturer ||
            a->mSelector == kAudioDevicePropertyDeviceUID || a->mSelector == kAudioDevicePropertyModelUID ||
            a->mSelector == kAudioPlugInPropertyResourceBundle)) CFRelease(*(CFStringRef *)buf);
        *out = got;
    }
    return e;
}

static OSStatus GetPropertyData(AudioServerPlugInDriverRef d, AudioObjectID obj, pid_t pid, const AudioObjectPropertyAddress *a,
                                UInt32 qs, const void *q, UInt32 inDataSize, UInt32 *outDataSize, void *outData) {
    (void)d; (void)pid; (void)qs; (void)q;
    UInt32 sel = a->mSelector;
    if (obj == kPlugIn) {
        switch (sel) {
        case kAudioObjectPropertyBaseClass: WRITE(AudioClassID, kAudioObjectClassID);
        case kAudioObjectPropertyClass: WRITE(AudioClassID, kAudioPlugInClassID);
        case kAudioObjectPropertyOwner: WRITE(AudioObjectID, kAudioObjectUnknown);
        case kAudioObjectPropertyManufacturer: WRITE(CFStringRef, cfstr("omaflake"));
        case kAudioObjectPropertyOwnedObjects:
        case kAudioPlugInPropertyDeviceList:
            if (inDataSize < sizeof(AudioObjectID)) { *outDataSize = 0; return 0; }
            WRITE(AudioObjectID, kDevice);
        case kAudioPlugInPropertyTranslateUIDToDevice: {
            CFStringRef uid = q && qs == sizeof(CFStringRef) ? *(CFStringRef *)q : NULL;
            CFStringRef mine = cfstr(kDeviceUID);
            AudioObjectID id = uid && CFEqual(uid, mine) ? kDevice : kAudioObjectUnknown;
            CFRelease(mine);
            WRITE(AudioObjectID, id);
        }
        case kAudioPlugInPropertyResourceBundle: WRITE(CFStringRef, cfstr(""));
        }
        return kAudioHardwareUnknownPropertyError;
    }
    if (obj == kDevice) {
        switch (sel) {
        case kAudioObjectPropertyBaseClass: WRITE(AudioClassID, kAudioObjectClassID);
        case kAudioObjectPropertyClass: WRITE(AudioClassID, kAudioDeviceClassID);
        case kAudioObjectPropertyOwner: WRITE(AudioObjectID, kPlugIn);
        case kAudioObjectPropertyName: WRITE(CFStringRef, cfstr("omaflake Sound"));
        case kAudioObjectPropertyManufacturer: WRITE(CFStringRef, cfstr("omaflake"));
        case kAudioDevicePropertyDeviceUID: WRITE(CFStringRef, cfstr(kDeviceUID));
        case kAudioDevicePropertyModelUID: WRITE(CFStringRef, cfstr(kModelUID));
        case kAudioDevicePropertyTransportType: WRITE(UInt32, kAudioDeviceTransportTypeVirtual);
        case kAudioDevicePropertyClockDomain: WRITE(UInt32, 0);
        case kAudioDevicePropertyDeviceIsAlive: WRITE(UInt32, 1);
        case kAudioDevicePropertyDeviceIsRunning: WRITE(UInt32, gIOCount > 0);
        case kAudioDevicePropertyDeviceCanBeDefaultDevice: WRITE(UInt32, 1);
        case kAudioDevicePropertyDeviceCanBeDefaultSystemDevice:
            WRITE(UInt32, a->mScope != kAudioObjectPropertyScopeInput);
        case kAudioDevicePropertyLatency: WRITE(UInt32, a->mScope == kAudioObjectPropertyScopeInput ? kInTarget : atomic_load(&gLatencyFrames));
        case kAudioDevicePropertySafetyOffset: WRITE(UInt32, 0);
        case kAudioDevicePropertyNominalSampleRate: WRITE(Float64, kRate);
        case kAudioDevicePropertyAvailableNominalSampleRates: {
            AudioValueRange r = {kRate, kRate};
            if (inDataSize < sizeof r) { *outDataSize = 0; return 0; }
            WRITE(AudioValueRange, r);
        }
        case kAudioDevicePropertyIsHidden: WRITE(UInt32, 0);
        case kAudioDevicePropertyZeroTimeStampPeriod: WRITE(UInt32, kRingFrames);
        case kAudioDevicePropertyClockIsStable: WRITE(UInt32, 1);
        case kAudioDevicePropertyPreferredChannelsForStereo: {
            if (inDataSize < 2 * sizeof(UInt32)) return kAudioHardwareBadPropertySizeError;
            ((UInt32 *)outData)[0] = 1; ((UInt32 *)outData)[1] = 2; *outDataSize = 2 * sizeof(UInt32); return 0;
        }
        case kAudioObjectPropertyOwnedObjects:
        case kAudioDevicePropertyStreams: {
            AudioObjectID ids[2]; UInt32 n = 0;
            if (a->mScope != kAudioObjectPropertyScopeInput) ids[n++] = kStream;
            if (a->mScope != kAudioObjectPropertyScopeOutput) ids[n++] = kInStream;
            if (inDataSize / sizeof(AudioObjectID) < n) n = inDataSize / sizeof(AudioObjectID);
            memcpy(outData, ids, n * sizeof(AudioObjectID)); *outDataSize = n * sizeof(AudioObjectID); return 0;
        }
        case kAudioObjectPropertyControlList:
        case kAudioDevicePropertyRelatedDevices:
            if (sel == kAudioDevicePropertyRelatedDevices && inDataSize >= sizeof(AudioObjectID)) WRITE(AudioObjectID, kDevice);
            *outDataSize = 0; return 0;
        }
        return kAudioHardwareUnknownPropertyError;
    }
    if (obj == kStream || obj == kInStream) {
        int input = obj == kInStream;
        switch (sel) {
        case kAudioObjectPropertyBaseClass: WRITE(AudioClassID, kAudioObjectClassID);
        case kAudioObjectPropertyClass: WRITE(AudioClassID, kAudioStreamClassID);
        case kAudioObjectPropertyOwner: WRITE(AudioObjectID, kDevice);
        case kAudioObjectPropertyOwnedObjects: *outDataSize = 0; return 0;
        case kAudioStreamPropertyIsActive: WRITE(UInt32, 1);
        case kAudioStreamPropertyDirection: WRITE(UInt32, input);  // 0 output, 1 input
        case kAudioStreamPropertyTerminalType:
            WRITE(UInt32, input ? kAudioStreamTerminalTypeMicrophone : kAudioStreamTerminalTypeSpeaker);
        case kAudioStreamPropertyStartingChannel: WRITE(UInt32, 1);
        case kAudioStreamPropertyLatency: WRITE(UInt32, 0);
        case kAudioStreamPropertyVirtualFormat:
        case kAudioStreamPropertyPhysicalFormat: WRITE(AudioStreamBasicDescription, format());
        case kAudioStreamPropertyAvailableVirtualFormats:
        case kAudioStreamPropertyAvailablePhysicalFormats: {
            AudioStreamRangedDescription r = {format(), {kRate, kRate}};
            if (inDataSize < sizeof r) { *outDataSize = 0; return 0; }
            WRITE(AudioStreamRangedDescription, r);
        }
        }
        return kAudioHardwareUnknownPropertyError;
    }
    return kAudioHardwareBadObjectError;
}

static OSStatus SetPropertyData(AudioServerPlugInDriverRef d, AudioObjectID obj, pid_t pid, const AudioObjectPropertyAddress *a,
                                UInt32 qs, const void *q, UInt32 size, const void *data) {
    (void)d; (void)obj; (void)pid; (void)qs; (void)q;
    // only our one format and rate exist; accept setting them to what they are
    if (a->mSelector == kAudioDevicePropertyNominalSampleRate && size == sizeof(Float64) && *(const Float64 *)data == kRate) return 0;
    if ((a->mSelector == kAudioStreamPropertyVirtualFormat || a->mSelector == kAudioStreamPropertyPhysicalFormat) &&
        size == sizeof(AudioStreamBasicDescription) && ((const AudioStreamBasicDescription *)data)->mSampleRate == kRate) return 0;
    return kAudioHardwareUnsupportedOperationError;
}

// ---- IO

static OSStatus StartIO(AudioServerPlugInDriverRef d, AudioObjectID obj, UInt32 client) {
    (void)d; (void)client;
    if (obj != kDevice) return kAudioHardwareBadObjectError;
    pthread_mutex_lock(&gLock);
    if (gIOCount++ == 0) {
        gNumberTimeStamps = 0;
        gAnchorHostTime = mach_absolute_time();
        atomic_store(&gRunning, 1);
        semaphore_signal(gWake);
    }
    pthread_mutex_unlock(&gLock);
    return 0;
}

static OSStatus StopIO(AudioServerPlugInDriverRef d, AudioObjectID obj, UInt32 client) {
    (void)d; (void)client;
    if (obj != kDevice) return kAudioHardwareBadObjectError;
    pthread_mutex_lock(&gLock);
    if (gIOCount > 0 && --gIOCount == 0) { atomic_store(&gRunning, 0); semaphore_signal(gWake); }
    pthread_mutex_unlock(&gLock);
    return 0;
}

static OSStatus GetZeroTimeStamp(AudioServerPlugInDriverRef d, AudioObjectID obj, UInt32 client, Float64 *sampleTime, UInt64 *hostTime, UInt64 *seed) {
    (void)d; (void)obj; (void)client;
    UInt64 now = mach_absolute_time();
    Float64 ticksPerRing = gTicksPerFrame * kRingFrames;
    UInt64 next = gAnchorHostTime + (UInt64)((gNumberTimeStamps + 1) * ticksPerRing);
    if (next <= now) gNumberTimeStamps++;
    *sampleTime = gNumberTimeStamps * kRingFrames;
    *hostTime = gAnchorHostTime + (UInt64)(gNumberTimeStamps * ticksPerRing);
    *seed = 1;
    return 0;
}

static OSStatus WillDoIOOperation(AudioServerPlugInDriverRef d, AudioObjectID obj, UInt32 client, UInt32 op, Boolean *will, Boolean *inPlace) {
    (void)d; (void)obj; (void)client;
    *will = op == kAudioServerPlugInIOOperationWriteMix || op == kAudioServerPlugInIOOperationReadInput;
    *inPlace = true;
    return 0;
}
static OSStatus BeginIOOperation(AudioServerPlugInDriverRef d, AudioObjectID o, UInt32 c, UInt32 op, UInt32 n, const AudioServerPlugInIOCycleInfo *i) { (void)d; (void)o; (void)c; (void)op; (void)n; (void)i; return 0; }
static OSStatus EndIOOperation(AudioServerPlugInDriverRef d, AudioObjectID o, UInt32 c, UInt32 op, UInt32 n, const AudioServerPlugInIOCycleInfo *i) { (void)d; (void)o; (void)c; (void)op; (void)n; (void)i; return 0; }

static OSStatus DoIOOperation(AudioServerPlugInDriverRef d, AudioObjectID obj, AudioObjectID stream, UInt32 client, UInt32 op,
                              UInt32 frames, const AudioServerPlugInIOCycleInfo *cycle, void *main, void *secondary) {
    (void)d; (void)obj; (void)stream; (void)client; (void)secondary;
    if (op == kAudioServerPlugInIOOperationReadInput) {
        // the Mac's microphone, gInTarget behind the newest; silence until there is that much, and after a gap
        float *out = (float *)main;
        if (atomic_exchange(&gLastInput, mach_absolute_time()) == 0) semaphore_signal(gWake);
        uint64_t written = atomic_load(&gInWritten);
        if (!gInPlaying && gInEmptyFor >= 0) {
            if (written > gInRead) {   // packets again soon after running empty: a larger ring from now on
                if (gInTarget < kInTargetMax) gInTarget += 480;
                gInCalm = 0; gInEmptyFor = -1;
            } else if ((gInEmptyFor += frames) >= 24000) {
                gInEmptyFor = -1;
            }
        }
        if (gInPlaying) gInCalm += frames;
        if (gInTarget > kInTarget && gInCalm >= kInCalmFrames) { gInTarget -= 240; gInCalm = 0; }
        if (written - gInRead > gInTarget * 4) gInRead = written - gInTarget;   // far behind (drift, a burst)
        if (!gInPlaying && written - gInRead >= gInTarget) { gInPlaying = 1; gInSmoothed = (double)(written - gInRead); }
        // drift between the Mac's microphone clock and the guest's (plan B209): one frame more or less per IO cycle
        // while the averaged fill is off – as the runner's player does in the other direction. Averaged, it lies
        // about half a packet (5 ms) above gInTarget; a jump (far behind) or silence (empty) only beyond that.
        double fill = (double)(written - gInRead);
        gInSmoothed += (fill - gInSmoothed) * (frames < 48000 ? (double)frames / 48000 : 1);
        int skip = gInPlaying && gInSmoothed > (double)(gInTarget + 480) ? 1 : 0;
        int hold = gInPlaying && gInSmoothed < (double)gInTarget / 2 ? 1 : 0;
        for (UInt32 i = 0; i < frames; i++) {
            if (gInPlaying && gInRead < written) {
                if (skip && gInRead + 1 < written) { gInRead++; skip = 0; }
                for (int c = 0; c < kChannels; c++) out[i * kChannels + c] = gIn[(gInRead * kChannels + c) % (kInCapacity * kChannels)];
                if (hold) hold = 0; else gInRead++;
            } else {
                if (gInPlaying) gInEmptyFor = 0;
                gInPlaying = 0;
                for (int c = 0; c < kChannels; c++) out[i * kChannels + c] = 0;
            }
        }
        return 0;
    }
    if (op != kAudioServerPlugInIOOperationWriteMix || !atomic_load(&gRunning)) return 0;
    const float *in = (const float *)main;
    UInt32 done = 0;
    while (done < frames) {
        UInt32 n = frames - done; if (n > kMaxFrames) n = kMaxFrames;
        uint64_t w = atomic_load(&gRingWritten);
        Slot *slot = &gRing[w % kRingSlots];
        slot->header.magic = 0x6f6d6153; slot->header.seq = gSeq++;
        slot->header.sampleTime = (uint64_t)(cycle->mOutputTime.mSampleTime + done);
        slot->header.hostTime = cycle->mOutputTime.mHostTime;
        slot->header.frames = (uint16_t)n; slot->header.channels = kChannels;
        for (UInt32 i = 0; i < n * kChannels; i++) {
            float v = in[done * kChannels + i];
            if (v > 1) v = 1; else if (v < -1) v = -1;
            slot->samples[i] = (int16_t)(v * 32767);
        }
        atomic_store(&gRingWritten, w + 1);
        done += n;
    }
    semaphore_signal(gWake);
    return 0;
}
