// A microphone for the programs on this Mac that hears what the Yonda app plays into it.
//
// macOS has one way to offer other programs a microphone: a plug-in that its audio service
// loads. This one has two devices. "Yonda" is the microphone. "Yonda feed" is an output that
// is not listed: the app finds it by its UID and plays the voice into it. What is played for
// a sample time is heard at that sample time. Both are always there, and the microphone is
// silent while nobody plays: a program whose microphone goes away may turn to the Mac's own,
// and hear the room.
//
// The audio service calls DoIOOperation and GetZeroTimeStamp on a thread with a deadline.
// They take no lock and allocate nothing.

#include <CoreAudio/AudioServerPlugIn.h>
#include <mach/mach_time.h>
#include <pthread.h>
#include <stdatomic.h>
#include <string.h>

enum { kPlugIn = kAudioObjectPlugInObject, kMicrophone, kMicrophoneStream, kFeed, kFeedStream };

#define kUID "yonda.microphone"
#define kFeedUID "yonda.microphone.feed"
#define kBundleID "io.github.kinomotomio.yonda.microphone"
#define kRate 48000.0
/// Frames in the ring, a third of a second, and between two time stamps. Not below 10923,
/// which is the least macOS takes.
#define kPeriod 16384u

// MARK: The voice on its way from one device to the other

static _Atomic Float32 gRing[kPeriod];
/// The sample time after the last frame that is in the ring, and after the last that is being
/// put there. A frame lies there until the one a whole ring later takes its place.
static _Atomic UInt64 gWritten, gWriting;
/// How many use each device. Changed under the lock only.
static _Atomic UInt32 gFeeding, gListening;
static pthread_mutex_t gLock = PTHREAD_MUTEX_INITIALIZER;

static UInt64 gStart;
static Float64 gTicksPerFrame;

static void Clear(void) {
    atomic_store(&gWritten, 0);
    atomic_store(&gWriting, 0);
    for (UInt32 i = 0; i < kPeriod; i++) atomic_store_explicit(&gRing[i], 0, memory_order_relaxed);
}

static void Put(UInt64 at, const Float32 *frames, UInt32 count) {
    if (!atomic_load(&gFeeding) || count > kPeriod) return;
    UInt64 end = at + count, last = atomic_load_explicit(&gWritten, memory_order_relaxed);
    // There is one clock, and it does not go back.
    if (end < last) return;
    atomic_store_explicit(&gWriting, end, memory_order_relaxed);
    atomic_thread_fence(memory_order_release);
    // What was left out is silence, and not what lay there a ring ago.
    UInt64 gap = last && at > last ? at - last : 0;
    if (gap > kPeriod) gap = kPeriod;
    for (UInt64 t = at - gap; t < at; t++) atomic_store_explicit(&gRing[t % kPeriod], 0, memory_order_relaxed);
    for (UInt32 i = 0; i < count; i++) atomic_store_explicit(&gRing[(at + i) % kPeriod], frames[i], memory_order_relaxed);
    atomic_store_explicit(&gWritten, end, memory_order_release);
}

static void Take(UInt64 at, Float32 *frames, UInt32 count) {
    UInt64 end = atomic_load_explicit(&gWritten, memory_order_acquire);
    if (!atomic_load(&gFeeding)) end = 0;
    for (UInt32 i = 0; i < count; i++)
        frames[i] = at + i < end ? atomic_load_explicit(&gRing[(at + i) % kPeriod], memory_order_relaxed) : 0;
    // Written over by now, maybe while it was read.
    atomic_thread_fence(memory_order_acquire);
    UInt64 writing = atomic_load_explicit(&gWriting, memory_order_relaxed);
    for (UInt32 i = 0; i < count && at + i + kPeriod < writing; i++) frames[i] = 0;
}

// MARK: What the devices say of themselves

static Boolean IsDevice(AudioObjectID object) { return object == kMicrophone || object == kFeed; }
static Boolean IsStream(AudioObjectID object) { return object == kMicrophoneStream || object == kFeedStream; }
static Boolean IsInput(AudioObjectID object) { return object == kMicrophone || object == kMicrophoneStream; }
static Boolean IsKnown(AudioObjectID object) { return object >= kPlugIn && object <= kFeedStream; }

static AudioStreamBasicDescription Format(void) {
    return (AudioStreamBasicDescription){
        .mSampleRate = kRate, .mFormatID = kAudioFormatLinearPCM, .mFormatFlags = kAudioFormatFlagsNativeFloatPacked,
        .mBytesPerPacket = 4, .mFramesPerPacket = 1, .mBytesPerFrame = 4, .mChannelsPerFrame = 1, .mBitsPerChannel = 32,
    };
}

/// An answer: one value, or a list, of which a caller with little room gets as much as fits.
typedef struct {
    Boolean exists, isList;
    UInt32 itemSize, size;
    union {
        UInt32 number;
        Float64 rate;
        CFStringRef text;
        AudioObjectID objects[2];
        UInt32 channels[2];
        AudioValueRange range;
        AudioStreamBasicDescription format;
        AudioStreamRangedDescription ranged;
        AudioChannelLayout layout;
    } value;
} Answer;

#define NUMBER(x) return (Answer){.exists = true, .itemSize = 4, .size = 4, .value.number = (x)}
#define TEXT(x) return (Answer){.exists = true, .itemSize = sizeof(CFStringRef), .size = sizeof(CFStringRef), .value.text = CFSTR(x)}
#define EMPTY return (Answer){.exists = true, .isList = true, .itemSize = 4}

static Answer AnswerFor(AudioObjectID object, const AudioObjectPropertyAddress *address, UInt32 qualifierSize, const void *qualifier) {
    const Boolean isPlugIn = object == kPlugIn, isDevice = IsDevice(object), isStream = IsStream(object), isInput = IsInput(object);
    const AudioObjectPropertyScope scope = address->mScope;
    /// Whether what is asked of a device is about the side on which it has its stream.
    const Boolean hasStream = scope == kAudioObjectPropertyScopeGlobal
        || scope == (isInput ? kAudioObjectPropertyScopeInput : kAudioObjectPropertyScopeOutput);
    const Answer stream = {.exists = true, .isList = true, .itemSize = 4, .size = hasStream ? 4 : 0,
                           .value.objects = {isInput ? kMicrophoneStream : kFeedStream}};
    const Answer devices = {.exists = true, .isList = true, .itemSize = 4, .size = 8, .value.objects = {kMicrophone, kFeed}};

    if (!IsKnown(object)) return (Answer){0};

    // Left out are the names of elements and channels, a serial number, a firmware version,
    // an icon and an application to configure it: each may be missing, and macOS has its own
    // words then.
    switch (address->mSelector) {
    case kAudioObjectPropertyBaseClass: NUMBER(kAudioObjectClassID);
    case kAudioObjectPropertyClass: NUMBER(isPlugIn ? kAudioPlugInClassID : isDevice ? kAudioDeviceClassID : kAudioStreamClassID);
    case kAudioObjectPropertyOwner:
        NUMBER(isPlugIn ? kAudioObjectUnknown : isDevice ? kPlugIn : isInput ? kMicrophone : kFeed);
    case kAudioObjectPropertyOwnedObjects:
        // The classes wanted may be in the qualifier. macOS sorts the objects by itself.
        if (isPlugIn) return devices;
        if (isDevice) return stream;
        EMPTY;
    }

    if (isPlugIn) switch (address->mSelector) {
    case kAudioObjectPropertyManufacturer: TEXT("Yonda");
    case kAudioPlugInPropertyBundleID: TEXT(kBundleID);
    case kAudioPlugInPropertyResourceBundle: TEXT("");
    case kAudioPlugInPropertyDeviceList: return devices;
    case kAudioPlugInPropertyTranslateUIDToDevice: {
        CFStringRef uid = qualifierSize == sizeof(CFStringRef) && qualifier ? *(const CFStringRef *)qualifier : NULL;
        if (uid && CFEqual(uid, CFSTR(kUID))) NUMBER(kMicrophone);
        if (uid && CFEqual(uid, CFSTR(kFeedUID))) NUMBER(kFeed);
        NUMBER(kAudioObjectUnknown);
    }
    case kAudioPlugInPropertyBoxList:
    case kAudioPlugInPropertyClockDeviceList: EMPTY;
    case kAudioPlugInPropertyTranslateUIDToBox:
    case kAudioPlugInPropertyTranslateUIDToClockDevice: NUMBER(kAudioObjectUnknown);
    }

    if (isDevice) switch (address->mSelector) {
    case kAudioObjectPropertyName: if (isInput) TEXT("Yonda"); TEXT("Yonda feed");
    case kAudioObjectPropertyModelName: TEXT("Yonda");
    case kAudioObjectPropertyManufacturer: TEXT("Yonda");
    case kAudioDevicePropertyDeviceUID: if (isInput) TEXT(kUID); TEXT(kFeedUID);
    case kAudioDevicePropertyModelUID: TEXT("yonda.microphone.model");
    case kAudioDevicePropertyTransportType: NUMBER(kAudioDeviceTransportTypeVirtual);
    // Itself alone. The other one is to be found by its UID and not by looking around.
    case kAudioDevicePropertyRelatedDevices: return (Answer){.exists = true, .isList = true, .itemSize = 4, .size = 4, .value.objects = {object}};
    // The same for both, and for no other: they go by one clock.
    case kAudioDevicePropertyClockDomain: NUMBER('ynda');
    case kAudioDevicePropertyDeviceIsAlive: NUMBER(1);
    case kAudioDevicePropertyDeviceIsRunning: NUMBER(atomic_load(isInput ? &gListening : &gFeeding) > 0);
    // The person may choose it. Nothing here does.
    case kAudioDevicePropertyDeviceCanBeDefaultDevice: NUMBER(isInput && scope == kAudioObjectPropertyScopeInput);
    case kAudioDevicePropertyDeviceCanBeDefaultSystemDevice: NUMBER(0);
    case kAudioDevicePropertyIsHidden: NUMBER(!isInput);
    case kAudioDevicePropertyLatency:
    case kAudioDevicePropertySafetyOffset: NUMBER(0);
    case kAudioDevicePropertyStreams: return stream;
    case kAudioObjectPropertyControlList: EMPTY;
    case kAudioDevicePropertyNominalSampleRate: return (Answer){.exists = true, .itemSize = 8, .size = 8, .value.rate = kRate};
    case kAudioDevicePropertyAvailableNominalSampleRates:
        return (Answer){.exists = true, .isList = true, .itemSize = sizeof(AudioValueRange), .size = sizeof(AudioValueRange),
                        .value.range = {kRate, kRate}};
    case kAudioDevicePropertyPreferredChannelsForStereo: return (Answer){.exists = true, .itemSize = 8, .size = 8, .value.channels = {1, 1}};
    case kAudioDevicePropertyPreferredChannelLayout:
        return (Answer){.exists = true, .itemSize = offsetof(AudioChannelLayout, mChannelDescriptions),
                        .size = offsetof(AudioChannelLayout, mChannelDescriptions), .value.layout = {.mChannelLayoutTag = kAudioChannelLayoutTag_Mono}};
    // There is one format and nothing to set, so nothing to put back when it appears.
    case kAudioDevicePropertyWantsControlsRestored:
    case kAudioDevicePropertyWantsStreamFormatsRestored: NUMBER(0);
    case kAudioDevicePropertyZeroTimeStampPeriod: NUMBER(kPeriod);
    // It is the Mac's own, read exactly.
    case kAudioDevicePropertyClockAlgorithm: NUMBER(kAudioDeviceClockAlgorithmRaw);
    case kAudioDevicePropertyClockIsStable: NUMBER(1);
    }

    if (isStream) switch (address->mSelector) {
    case kAudioStreamPropertyIsActive: NUMBER(1);
    case kAudioStreamPropertyDirection: NUMBER(isInput);
    case kAudioStreamPropertyTerminalType: NUMBER(isInput ? kAudioStreamTerminalTypeMicrophone : kAudioStreamTerminalTypeLine);
    case kAudioStreamPropertyStartingChannel: NUMBER(1);
    case kAudioStreamPropertyLatency: NUMBER(0);
    case kAudioStreamPropertyVirtualFormat:
    case kAudioStreamPropertyPhysicalFormat:
        return (Answer){.exists = true, .itemSize = sizeof(AudioStreamBasicDescription), .size = sizeof(AudioStreamBasicDescription), .value.format = Format()};
    case kAudioStreamPropertyAvailableVirtualFormats:
    case kAudioStreamPropertyAvailablePhysicalFormats:
        return (Answer){.exists = true, .isList = true, .itemSize = sizeof(AudioStreamRangedDescription), .size = sizeof(AudioStreamRangedDescription),
                        .value.ranged = {Format(), {kRate, kRate}}};
    }
    return (Answer){0};
}

static Boolean HasProperty(AudioServerPlugInDriverRef driver, AudioObjectID object, pid_t client, const AudioObjectPropertyAddress *address) {
    return address && AnswerFor(object, address, 0, NULL).exists;
}

/// A program may set the rate or the format before it uses a device. It is told that this
/// worked when it asks for the one there is.
static Boolean IsSettable(const AudioObjectPropertyAddress *address) {
    switch (address->mSelector) {
    case kAudioDevicePropertyNominalSampleRate:
    case kAudioStreamPropertyVirtualFormat:
    case kAudioStreamPropertyPhysicalFormat: return true;
    default: return false;
    }
}

static OSStatus Known(AudioObjectID object, const AudioObjectPropertyAddress *address) {
    if (!address) return kAudioHardwareIllegalOperationError;
    if (!IsKnown(object)) return kAudioHardwareBadObjectError;
    return AnswerFor(object, address, 0, NULL).exists ? noErr : kAudioHardwareUnknownPropertyError;
}

static OSStatus IsPropertySettable(
    AudioServerPlugInDriverRef driver, AudioObjectID object, pid_t client, const AudioObjectPropertyAddress *address, Boolean *settable) {
    OSStatus problem = Known(object, address);
    if (!settable) return kAudioHardwareIllegalOperationError;
    *settable = !problem && IsSettable(address);
    return problem;
}

static OSStatus GetPropertyDataSize(
    AudioServerPlugInDriverRef driver, AudioObjectID object, pid_t client, const AudioObjectPropertyAddress *address, UInt32 qualifierSize,
    const void *qualifier, UInt32 *size) {
    OSStatus problem = Known(object, address);
    if (!size) return kAudioHardwareIllegalOperationError;
    *size = problem ? 0 : AnswerFor(object, address, qualifierSize, qualifier).size;
    return problem;
}

static OSStatus GetPropertyData(
    AudioServerPlugInDriverRef driver, AudioObjectID object, pid_t client, const AudioObjectPropertyAddress *address, UInt32 qualifierSize,
    const void *qualifier, UInt32 room, UInt32 *size, void *data) {
    OSStatus problem = Known(object, address);
    if (!size || (!data && room)) return kAudioHardwareIllegalOperationError;
    *size = 0;
    if (problem) return problem;
    const Answer answer = AnswerFor(object, address, qualifierSize, qualifier);
    if (!answer.isList && room < answer.size) return kAudioHardwareBadPropertySizeError;
    *size = answer.size <= room ? answer.size : room - room % answer.itemSize;
    if (*size) memcpy(data, &answer.value, *size);
    return noErr;
}

static OSStatus SetPropertyData(
    AudioServerPlugInDriverRef driver, AudioObjectID object, pid_t client, const AudioObjectPropertyAddress *address, UInt32 qualifierSize,
    const void *qualifier, UInt32 size, const void *data) {
    OSStatus problem = Known(object, address);
    if (problem) return problem;
    if (!IsSettable(address)) return kAudioHardwareUnsupportedOperationError;
    if (size != AnswerFor(object, address, 0, NULL).size || !data) return kAudioHardwareBadPropertySizeError;
    if (IsDevice(object)) return *(const Float64 *)data == kRate ? noErr : kAudioHardwareIllegalOperationError;
    const AudioStreamBasicDescription own = Format(), *wanted = data;
    const Boolean isOwn = wanted->mSampleRate == own.mSampleRate && wanted->mFormatID == own.mFormatID
        && wanted->mChannelsPerFrame == own.mChannelsPerFrame && wanted->mBitsPerChannel == own.mBitsPerChannel
        && (wanted->mFormatFlags & kAudioFormatFlagIsFloat);
    return isOwn ? noErr : kAudioDeviceUnsupportedFormatError;
}

// MARK: Running

static OSStatus Initialize(AudioServerPlugInDriverRef driver, AudioServerPlugInHostRef host) {
    // Nothing about the devices ever changes, so there is nothing to tell the host.
    struct mach_timebase_info base;
    mach_timebase_info(&base);
    gTicksPerFrame = 1e9 * base.denom / base.numer / kRate;
    gStart = mach_absolute_time();
    return noErr;
}

static OSStatus StartIO(AudioServerPlugInDriverRef driver, AudioObjectID device, UInt32 client) {
    if (!IsDevice(device)) return kAudioHardwareBadObjectError;
    pthread_mutex_lock(&gLock);
    if (device == kMicrophone) {
        atomic_fetch_add(&gListening, 1);
    } else {
        if (!atomic_load(&gFeeding)) Clear();
        atomic_fetch_add(&gFeeding, 1);
    }
    pthread_mutex_unlock(&gLock);
    return noErr;
}

static OSStatus StopIO(AudioServerPlugInDriverRef driver, AudioObjectID device, UInt32 client) {
    if (!IsDevice(device)) return kAudioHardwareBadObjectError;
    _Atomic UInt32 *users = device == kMicrophone ? &gListening : &gFeeding;
    pthread_mutex_lock(&gLock);
    if (atomic_load(users) && atomic_fetch_sub(users, 1) == 1 && device == kFeed) Clear();
    pthread_mutex_unlock(&gLock);
    return noErr;
}

/// One clock for both, from when the plug-in was loaded: a time in one is the same time in
/// the other.
static OSStatus GetZeroTimeStamp(
    AudioServerPlugInDriverRef driver, AudioObjectID device, UInt32 client, Float64 *sampleTime, UInt64 *hostTime, UInt64 *seed) {
    if (!IsDevice(device)) return kAudioHardwareBadObjectError;
    const Float64 ticks = gTicksPerFrame * kPeriod;
    const UInt64 periods = (UInt64)((Float64)(mach_absolute_time() - gStart) / ticks);
    *sampleTime = (Float64)periods * kPeriod;
    *hostTime = gStart + (UInt64)((Float64)periods * ticks);
    *seed = 1;
    return noErr;
}

static Boolean Does(AudioObjectID device, UInt32 operation) {
    return (device == kMicrophone && operation == kAudioServerPlugInIOOperationReadInput)
        || (device == kFeed && operation == kAudioServerPlugInIOOperationWriteMix);
}

static OSStatus WillDoIOOperation(
    AudioServerPlugInDriverRef driver, AudioObjectID device, UInt32 client, UInt32 operation, Boolean *willDo, Boolean *inPlace) {
    if (!IsDevice(device)) return kAudioHardwareBadObjectError;
    if (willDo) *willDo = Does(device, operation);
    if (inPlace) *inPlace = true;
    return noErr;
}

static OSStatus BeginOrEndIOOperation(
    AudioServerPlugInDriverRef driver, AudioObjectID device, UInt32 client, UInt32 operation, UInt32 frames, const AudioServerPlugInIOCycleInfo *cycle) {
    return IsDevice(device) ? noErr : kAudioHardwareBadObjectError;
}

static UInt64 Frame(const AudioTimeStamp *time) { return time->mSampleTime > 0 ? (UInt64)time->mSampleTime : 0; }

static OSStatus DoIOOperation(
    AudioServerPlugInDriverRef driver, AudioObjectID device, AudioObjectID stream, UInt32 client, UInt32 operation, UInt32 frames,
    const AudioServerPlugInIOCycleInfo *cycle, void *buffer, void *second) {
    if (!IsDevice(device)) return kAudioHardwareBadObjectError;
    if (!Does(device, operation) || !buffer) return noErr;
    if (device == kFeed) Put(Frame(&cycle->mOutputTime), buffer, frames);
    else Take(Frame(&cycle->mInputTime), buffer, frames);
    return noErr;
}

// MARK: How macOS finds all this

static OSStatus CreateDevice(
    AudioServerPlugInDriverRef driver, CFDictionaryRef description, const AudioServerPlugInClientInfo *client, AudioObjectID *device) {
    return kAudioHardwareUnsupportedOperationError;
}
static OSStatus DestroyDevice(AudioServerPlugInDriverRef driver, AudioObjectID device) { return kAudioHardwareUnsupportedOperationError; }
static OSStatus DeviceClient(AudioServerPlugInDriverRef driver, AudioObjectID device, const AudioServerPlugInClientInfo *client) {
    return IsDevice(device) ? noErr : kAudioHardwareBadObjectError;
}
static OSStatus ConfigurationChange(AudioServerPlugInDriverRef driver, AudioObjectID device, UInt64 action, void *info) {
    return IsDevice(device) ? noErr : kAudioHardwareBadObjectError;
}

static HRESULT QueryInterface(void *driver, REFIID id, LPVOID *interface);
/// There is one, for as long as the process lives.
static ULONG Count(void *driver) { return 1; }

static AudioServerPlugInDriverInterface gInterface = {
    NULL, QueryInterface, Count, Count, Initialize, CreateDevice, DestroyDevice, DeviceClient, DeviceClient, ConfigurationChange,
    ConfigurationChange, HasProperty, IsPropertySettable, GetPropertyDataSize, GetPropertyData, SetPropertyData, StartIO, StopIO,
    GetZeroTimeStamp, WillDoIOOperation, BeginOrEndIOOperation, DoIOOperation, BeginOrEndIOOperation,
};
static AudioServerPlugInDriverInterface *gDriver = &gInterface;

static HRESULT QueryInterface(void *driver, REFIID id, LPVOID *interface) {
    if (!interface) return E_POINTER;
    CFUUIDRef wanted = CFUUIDCreateFromUUIDBytes(NULL, id);
    const Boolean isOurs = CFEqual(wanted, IUnknownUUID) || CFEqual(wanted, kAudioServerPlugInDriverInterfaceUUID);
    CFRelease(wanted);
    *interface = isOurs ? &gDriver : NULL;
    return isOurs ? S_OK : E_NOINTERFACE;
}

/// Named in the Info.plist.
__attribute__((visibility("default"))) void *YondaMicrophoneFactory(CFAllocatorRef allocator, CFUUIDRef type) {
    return CFEqual(type, kAudioServerPlugInTypeUUID) ? &gDriver : NULL;
}
