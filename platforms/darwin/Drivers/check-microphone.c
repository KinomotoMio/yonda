// Loads the built plug-in into this process, as macOS's audio service would, and tries it
// there: Scripts/check-microphone.sh. Nothing is installed and no audio device is opened.

#include <CoreAudio/AudioServerPlugIn.h>
#include <mach/mach_time.h>
#include <math.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#define CHECK(x, ...) do { if (!(x)) { fprintf(stderr, "line %d: %s: ", __LINE__, #x); fprintf(stderr, "" __VA_ARGS__); fputc('\n', stderr); exit(1); } } while (0)

enum { kGlobal = kAudioObjectPropertyScopeGlobal, kIn = kAudioObjectPropertyScopeInput, kOut = kAudioObjectPropertyScopeOutput };
enum { kFrames = 512, kPeriod = 16384 };

static AudioServerPlugInDriverRef driver;

static AudioObjectPropertyAddress At(AudioObjectPropertySelector selector, AudioObjectPropertyScope scope) {
    return (AudioObjectPropertyAddress){selector, scope, kAudioObjectPropertyElementMain};
}

static const char *Name(UInt32 selector) {
    static char name[5];
    for (int i = 0; i < 4; i++) name[i] = (char)(selector >> (24 - 8 * i));
    return name;
}

/// One property with all the room it wants, with none, with a byte too little and with more
/// than it needs. Whatever room there is, nothing is written beyond it.
static UInt32 Get(AudioObjectID object, AudioObjectPropertySelector selector, AudioObjectPropertyScope scope, const void *qualifier, void *out, UInt32 room) {
    const AudioObjectPropertyAddress address = At(selector, scope);
    const UInt32 qualifierSize = qualifier ? sizeof(CFStringRef) : 0;
    UInt32 whole = 0;
    CHECK((*driver)->HasProperty(driver, object, 0, &address), "%u %s", object, Name(selector));
    CHECK(!(*driver)->GetPropertyDataSize(driver, object, 0, &address, qualifierSize, qualifier, &whole), "%u %s", object, Name(selector));
    CHECK(whole <= room, "%u %s wants %u", object, Name(selector), whole);
    for (UInt32 given = 0; given <= whole + 8; given++) {
        UInt8 bytes[512];
        UInt32 size = 0xdead;
        memset(bytes, 0xa5, sizeof bytes);
        const OSStatus status = (*driver)->GetPropertyData(driver, object, 0, &address, qualifierSize, qualifier, given, &size, bytes);
        CHECK(size <= given, "%u %s says %u of %u", object, Name(selector), size, given);
        for (UInt32 i = size; i < sizeof bytes; i++) CHECK(bytes[i] == 0xa5, "%u %s writes beyond %u", object, Name(selector), given);
        CHECK(given < whole || (status == noErr && size == whole), "%u %s: %d, %u of %u", object, Name(selector), status, size, whole);
        CHECK(given >= whole || status == noErr || status == kAudioHardwareBadPropertySizeError, "%u %s: %d", object, Name(selector), status);
        if (given == whole) memcpy(out, bytes, whole);
    }
    Boolean settable;
    CHECK(!(*driver)->IsPropertySettable(driver, object, 0, &address, &settable), "%u %s", object, Name(selector));
    return whole;
}

static UInt32 Number(AudioObjectID object, AudioObjectPropertySelector selector, AudioObjectPropertyScope scope) {
    UInt32 number = 0;
    CHECK(Get(object, selector, scope, NULL, &number, sizeof number) == sizeof number, "%s", Name(selector));
    return number;
}

static Boolean Says(AudioObjectID object, AudioObjectPropertySelector selector, CFStringRef wanted) {
    CFStringRef text = NULL;
    CHECK(Get(object, selector, kGlobal, NULL, &text, sizeof text) == sizeof text, "%s", Name(selector));
    const Boolean same = CFEqual(text, wanted);
    CFRelease(text);
    return same;
}

static AudioObjectID Device(CFStringRef uid) {
    AudioObjectID device = 0;
    Get(kAudioObjectPlugInObject, kAudioPlugInPropertyTranslateUIDToDevice, kGlobal, &uid, &device, sizeof device);
    return device;
}

static void Properties(AudioObjectID microphone, AudioObjectID feed) {
    UInt8 any[512];
    const AudioObjectPropertySelector every[] = {kAudioObjectPropertyBaseClass, kAudioObjectPropertyClass, kAudioObjectPropertyOwner, kAudioObjectPropertyOwnedObjects};
    const AudioObjectPropertySelector plugIn[] = {
        kAudioObjectPropertyManufacturer, kAudioPlugInPropertyBundleID, kAudioPlugInPropertyResourceBundle, kAudioPlugInPropertyDeviceList,
        kAudioPlugInPropertyTranslateUIDToDevice, kAudioPlugInPropertyBoxList, kAudioPlugInPropertyTranslateUIDToBox,
        kAudioPlugInPropertyClockDeviceList, kAudioPlugInPropertyTranslateUIDToClockDevice,
    };
    const AudioObjectPropertySelector device[] = {
        kAudioObjectPropertyName, kAudioObjectPropertyModelName, kAudioObjectPropertyManufacturer, kAudioDevicePropertyDeviceUID,
        kAudioDevicePropertyModelUID, kAudioDevicePropertyTransportType, kAudioDevicePropertyRelatedDevices, kAudioDevicePropertyClockDomain,
        kAudioDevicePropertyDeviceIsAlive, kAudioDevicePropertyDeviceIsRunning, kAudioDevicePropertyDeviceCanBeDefaultDevice,
        kAudioDevicePropertyDeviceCanBeDefaultSystemDevice, kAudioDevicePropertyLatency, kAudioDevicePropertyStreams, kAudioObjectPropertyControlList,
        kAudioDevicePropertySafetyOffset, kAudioDevicePropertyNominalSampleRate, kAudioDevicePropertyAvailableNominalSampleRates,
        kAudioDevicePropertyIsHidden, kAudioDevicePropertyPreferredChannelsForStereo, kAudioDevicePropertyPreferredChannelLayout,
        kAudioDevicePropertyWantsControlsRestored, kAudioDevicePropertyWantsStreamFormatsRestored, kAudioDevicePropertyZeroTimeStampPeriod,
        kAudioDevicePropertyClockAlgorithm, kAudioDevicePropertyClockIsStable,
    };
    const AudioObjectPropertySelector stream[] = {
        kAudioStreamPropertyIsActive, kAudioStreamPropertyDirection, kAudioStreamPropertyTerminalType, kAudioStreamPropertyStartingChannel,
        kAudioStreamPropertyLatency, kAudioStreamPropertyVirtualFormat, kAudioStreamPropertyAvailableVirtualFormats,
        kAudioStreamPropertyPhysicalFormat, kAudioStreamPropertyAvailablePhysicalFormats,
    };
#define ALL(object, list) for (size_t i = 0; i < sizeof list / sizeof *list; i++) Get(object, list[i], kGlobal, NULL, any, sizeof any)
    AudioObjectID devices[2] = {0}, streams[2] = {0};
    CHECK(Get(kAudioObjectPlugInObject, kAudioPlugInPropertyDeviceList, kGlobal, NULL, devices, sizeof devices) == sizeof devices);
    CHECK(devices[0] == microphone && devices[1] == feed);
    CHECK(Get(microphone, kAudioDevicePropertyStreams, kIn, NULL, &streams[0], 4) == 4 && Get(microphone, kAudioDevicePropertyStreams, kOut, NULL, any, 4) == 0);
    CHECK(Get(feed, kAudioDevicePropertyStreams, kOut, NULL, &streams[1], 4) == 4 && Get(feed, kAudioDevicePropertyStreams, kIn, NULL, any, 4) == 0);
    const AudioObjectID objects[] = {kAudioObjectPlugInObject, microphone, feed, streams[0], streams[1]};
    for (int i = 0; i < 5; i++) ALL(objects[i], every);
    ALL(kAudioObjectPlugInObject, plugIn);
    for (int k = 0; k < 2; k++) {
        ALL(devices[k], device);
        ALL(streams[k], stream);
        CHECK(Number(devices[k], kAudioObjectPropertyOwner, kGlobal) == kAudioObjectPlugInObject && Number(streams[k], kAudioObjectPropertyOwner, kGlobal) == devices[k]);
        CHECK(Number(devices[k], kAudioObjectPropertyClass, kGlobal) == kAudioDeviceClassID && Number(streams[k], kAudioObjectPropertyClass, kGlobal) == kAudioStreamClassID);
        CHECK(Number(devices[k], kAudioDevicePropertyZeroTimeStampPeriod, kGlobal) == kPeriod);
        CHECK(Number(devices[k], kAudioDevicePropertyDeviceCanBeDefaultSystemDevice, kOut) == 0);
        AudioStreamBasicDescription format;
        Get(streams[k], kAudioStreamPropertyVirtualFormat, kGlobal, NULL, &format, sizeof format);
        CHECK(format.mSampleRate == 48000 && format.mChannelsPerFrame == 1 && format.mBitsPerChannel == 32 && (format.mFormatFlags & kAudioFormatFlagIsFloat));

        // To set what it has is no mistake, and to set something else is refused.
        AudioObjectPropertyAddress address = At(kAudioStreamPropertyVirtualFormat, kGlobal);
        CHECK(!(*driver)->SetPropertyData(driver, streams[k], 0, &address, 0, NULL, sizeof format, &format));
        format.mSampleRate = 44100;
        CHECK((*driver)->SetPropertyData(driver, streams[k], 0, &address, 0, NULL, sizeof format, &format));
        address = At(kAudioDevicePropertyNominalSampleRate, kGlobal);
        Float64 rate = 48000;
        CHECK(!(*driver)->SetPropertyData(driver, devices[k], 0, &address, 0, NULL, sizeof rate, &rate));
        rate = 44100;
        CHECK((*driver)->SetPropertyData(driver, devices[k], 0, &address, 0, NULL, sizeof rate, &rate));
        CHECK((*driver)->SetPropertyData(driver, devices[k], 0, &address, 0, NULL, 4, &rate) == kAudioHardwareBadPropertySizeError);
        address = At(kAudioObjectPropertyName, kGlobal);
        CHECK((*driver)->SetPropertyData(driver, devices[k], 0, &address, 0, NULL, 4, &rate));
    }
    CHECK(Says(microphone, kAudioObjectPropertyName, CFSTR("Yonda")) && Says(microphone, kAudioDevicePropertyDeviceUID, CFSTR("yonda.microphone")));
    CHECK(Says(feed, kAudioDevicePropertyDeviceUID, CFSTR("yonda.microphone.feed")));
    CHECK(!Number(microphone, kAudioDevicePropertyIsHidden, kGlobal) && Number(feed, kAudioDevicePropertyIsHidden, kGlobal));
    CHECK(Number(microphone, kAudioDevicePropertyDeviceCanBeDefaultDevice, kIn) && !Number(microphone, kAudioDevicePropertyDeviceCanBeDefaultDevice, kOut));
    CHECK(!Number(feed, kAudioDevicePropertyDeviceCanBeDefaultDevice, kIn) && !Number(feed, kAudioDevicePropertyDeviceCanBeDefaultDevice, kOut));
    CHECK(Number(microphone, kAudioDevicePropertyClockDomain, kGlobal) == Number(feed, kAudioDevicePropertyClockDomain, kGlobal));

    // What there is not.
    AudioObjectPropertyAddress address = At('none', kGlobal);
    UInt32 size;
    CHECK(!(*driver)->HasProperty(driver, microphone, 0, &address));
    CHECK((*driver)->GetPropertyDataSize(driver, microphone, 0, &address, 0, NULL, &size) == kAudioHardwareUnknownPropertyError);
    CHECK((*driver)->GetPropertyData(driver, microphone, 0, &address, 0, NULL, sizeof any, &size, any) == kAudioHardwareUnknownPropertyError);
    address = At(kAudioObjectPropertyName, kGlobal);
    CHECK((*driver)->GetPropertyData(driver, 99, 0, &address, 0, NULL, sizeof any, &size, any) == kAudioHardwareBadObjectError);
    CHECK(Device(CFSTR("somebody.else")) == kAudioObjectUnknown);
}

static Float32 Voice(UInt64 time) { return sinf((Float32)(time % 48000) * 0.0288f); }

static void Play(AudioObjectID feed, UInt64 time) {
    Float32 frames[kFrames];
    AudioServerPlugInIOCycleInfo cycle = {.mOutputTime.mSampleTime = (Float64)time};
    for (UInt32 i = 0; i < kFrames; i++) frames[i] = Voice(time + i);
    CHECK(!(*driver)->DoIOOperation(driver, feed, 0, 1, kAudioServerPlugInIOOperationWriteMix, kFrames, &cycle, frames, NULL));
}

/// How many of the frames from `time` on are what was played for that time. The rest has to
/// be silence.
static UInt32 Heard(AudioObjectID microphone, UInt64 time) {
    Float32 frames[kFrames];
    AudioServerPlugInIOCycleInfo cycle = {.mInputTime.mSampleTime = (Float64)time};
    for (UInt32 i = 0; i < kFrames; i++) frames[i] = 9;
    CHECK(!(*driver)->DoIOOperation(driver, microphone, 0, 2, kAudioServerPlugInIOOperationReadInput, kFrames, &cycle, frames, NULL));
    UInt32 heard = 0;
    for (UInt32 i = 0; i < kFrames; i++) {
        if (frames[i] == Voice(time + i)) heard++;
        else CHECK(frames[i] == 0, "at %llu: %f for %f", time + i, frames[i], Voice(time + i));
    }
    return heard;
}

static void Sound(AudioObjectID microphone, AudioObjectID feed) {
    const UInt64 begin = 48000 * 60 + 77;
    CHECK(Heard(microphone, begin) <= 1, "nobody speaks");
    CHECK(!(*driver)->StartIO(driver, microphone, 2) && !(*driver)->StartIO(driver, feed, 1));
    CHECK(Number(microphone, kAudioDevicePropertyDeviceIsRunning, kGlobal) && Number(feed, kAudioDevicePropertyDeviceIsRunning, kGlobal));
    // Four seconds, heard two cycles after they are played.
    UInt64 time = begin;
    for (int cycle = 0; cycle < 400; cycle++, time += kFrames) {
        Play(feed, time + 2 * kFrames);
        const UInt32 heard = Heard(microphone, time);
        CHECK(cycle < 2 ? heard <= 6 : heard == kFrames, "cycle %d: %u", cycle, heard);
    }
    CHECK(Heard(microphone, time + 2 * kFrames) <= 6, "not played yet");
    CHECK(Heard(microphone, time + kFrames + kFrames / 2) < kFrames, "half of it is there");
    CHECK(Heard(microphone, time + 2 * kFrames - kPeriod) == kFrames, "the oldest that is kept");
    CHECK(Heard(microphone, time + kFrames - kPeriod) <= 6, "written over");

    // Somebody was busy, and two cycles were not played: they are silent, and not what lay there.
    Play(feed, time + 4 * kFrames);
    CHECK(Heard(microphone, time + 2 * kFrames) <= 6 && Heard(microphone, time + 3 * kFrames) <= 6);
    CHECK(Heard(microphone, time + kFrames) == kFrames && Heard(microphone, time + 4 * kFrames) == kFrames);
    // For longer than the ring is.
    Play(feed, time + 4 * kFrames + 3 * kPeriod);
    CHECK(Heard(microphone, time + 4 * kFrames) <= 6 && Heard(microphone, time + 3 * kFrames + 3 * kPeriod) <= 6);
    CHECK(Heard(microphone, time + 4 * kFrames + 3 * kPeriod) == kFrames);

    // A second player leaves, and the first is still heard. When it stops, so does everything.
    CHECK(!(*driver)->StartIO(driver, feed, 3) && !(*driver)->StopIO(driver, feed, 3));
    CHECK(Heard(microphone, time + 4 * kFrames + 3 * kPeriod) == kFrames);
    CHECK(!(*driver)->StopIO(driver, feed, 1));
    CHECK(Heard(microphone, time + 4 * kFrames + 3 * kPeriod) <= 6, "it stopped");
    Play(feed, time + 5 * kFrames + 3 * kPeriod);
    CHECK(!(*driver)->StartIO(driver, feed, 1));
    CHECK(Heard(microphone, time + 4 * kFrames + 3 * kPeriod) <= 6 && Heard(microphone, time + 5 * kFrames + 3 * kPeriod) <= 6, "nothing of before comes back");
    CHECK(!(*driver)->StopIO(driver, feed, 1) && !(*driver)->StopIO(driver, microphone, 2));
    CHECK(!Number(microphone, kAudioDevicePropertyDeviceIsRunning, kGlobal) && !Number(feed, kAudioDevicePropertyDeviceIsRunning, kGlobal));
}

static _Atomic UInt64 played;
static _Atomic Boolean ended;
static void *Player(void *feed) {
    for (UInt64 time = 1000; !atomic_load(&ended); time += kFrames) {
        Play(*(AudioObjectID *)feed, time);
        atomic_store(&played, time + kFrames);
    }
    return NULL;
}

/// Both at once, as fast as they go: whatever is heard is what was played for that time.
static void AtOnce(AudioObjectID microphone, AudioObjectID feed) {
    pthread_t player;
    UInt64 heard = 0;
    CHECK(!(*driver)->StartIO(driver, feed, 1));
    CHECK(!pthread_create(&player, NULL, Player, &feed));
    while (atomic_load(&played) < 2 * kPeriod) usleep(100);
    for (int i = 0; i < 40000; i++) heard += Heard(microphone, atomic_load(&played) - (UInt64)(i % 40 + 1) * kFrames);
    atomic_store(&ended, true);
    pthread_join(player, NULL);
    CHECK(heard > 0 && !(*driver)->StopIO(driver, feed, 1));
}

static void Clock(AudioObjectID microphone, AudioObjectID feed) {
    Float64 sample[2], before = -1;
    UInt64 host[2], seed[2], hostBefore = 0;
    for (int i = 0; i < 50; i++, usleep(20000)) {
        CHECK(!(*driver)->GetZeroTimeStamp(driver, microphone, 2, &sample[0], &host[0], &seed[0]));
        CHECK(!(*driver)->GetZeroTimeStamp(driver, feed, 1, &sample[1], &host[1], &seed[1]));
        if (sample[0] != sample[1]) continue;  // The period ended in between.
        CHECK(host[0] == host[1] && seed[0] == seed[1] && fmod(sample[0], kPeriod) == 0 && host[0] <= mach_absolute_time());
        CHECK(before < 0 || (sample[0] >= before && (sample[0] > before) == (host[0] > hostBefore)));
        before = sample[0];
        hostBefore = host[0];
    }
    CHECK(before >= 2 * kPeriod, "a second went by: %f", before);
}

int main(int count, char **words) {
    CHECK(count == 2, "say which bundle");
    CFURLRef place = CFURLCreateFromFileSystemRepresentation(NULL, (const UInt8 *)words[1], (CFIndex)strlen(words[1]), true);
    CFPlugInRef plugIn = CFPlugInCreate(NULL, place);
    CHECK(plugIn, "%s is no plug-in", words[1]);
    CFArrayRef factories = CFPlugInFindFactoriesForPlugInTypeInPlugIn(kAudioServerPlugInTypeUUID, plugIn);
    CHECK(factories && CFArrayGetCount(factories) == 1);
    IUnknownVTbl **unknown = CFPlugInInstanceCreate(NULL, CFArrayGetValueAtIndex(factories, 0), kAudioServerPlugInTypeUUID);
    CHECK(unknown, "it could not be loaded");
    void *other = &other;
    CHECK((*unknown)->QueryInterface(unknown, CFUUIDGetUUIDBytes(kAudioServerPlugInTypeUUID), &other) == E_NOINTERFACE && !other);
    CHECK(!(*unknown)->QueryInterface(unknown, CFUUIDGetUUIDBytes(kAudioServerPlugInDriverInterfaceUUID), (void **)&driver) && driver);

    static const AudioServerPlugInHostInterface host;  // It has nothing to tell the host, so nothing is called.
    CHECK(!(*driver)->Initialize(driver, &host));
    const AudioObjectID microphone = Device(CFSTR("yonda.microphone")), feed = Device(CFSTR("yonda.microphone.feed"));
    CHECK(microphone && feed && microphone != feed);
    Boolean reads, writes, inPlace;
    CHECK(!(*driver)->WillDoIOOperation(driver, microphone, 2, kAudioServerPlugInIOOperationReadInput, &reads, &inPlace) && reads && inPlace);
    CHECK(!(*driver)->WillDoIOOperation(driver, feed, 1, kAudioServerPlugInIOOperationWriteMix, &writes, &inPlace) && writes && inPlace);
    CHECK(!(*driver)->WillDoIOOperation(driver, feed, 1, kAudioServerPlugInIOOperationReadInput, &reads, &inPlace) && !reads);
    Properties(microphone, feed);
    Sound(microphone, feed);
    AtOnce(microphone, feed);
    Clock(microphone, feed);
    printf("the microphone hears what is played into it, and nothing else\n");
    return 0;
}
