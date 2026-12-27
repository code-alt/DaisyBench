// Records a rising signal as a WAV file, looks at the card and plays the file.
#include "daisy_seed.h"
#include "fatfs.h"

using namespace daisy;

constexpr int kFrames = 6000;

enum State
{
    kRecording,
    kSaving,
    kPlaying,
};

DaisySeed        hw;
SdmmcHandler     sd;
FatFSInterface   fsi;
WavWriter<4096>  writer;
WavPlayer<4096>  player;
FileTable<8>     files;
WaveTableLoader  loader;
float            table[kFrames + 64];
std::atomic<int> state = kRecording;

float Ramp(int frame)
{
    return static_cast<float>(frame) / kFrames;
}

void Callback(AudioHandle::InputBuffer, AudioHandle::OutputBuffer out, size_t size)
{
    static int frame = 0;
    for(size_t i = 0; i < size; i++)
    {
        float sample = 0.0f;
        if(state == kRecording)
        {
            const float value = Ramp(frame);
            writer.Sample(&value);
            if(++frame == kFrames)
                state = kSaving;
        }
        else if(state == kPlaying)
        {
            player.Stream(&sample, 1);
        }
        out[0][i] = out[1][i] = sample;
    }
}

int main()
{
    hw.Init();
    hw.StartLog();
    SdmmcHandler::Config config;
    config.Defaults();
    sd.Init(config);
    fsi.Init(FatFSInterface::Config::MEDIA_SD);
    hw.PrintLine("mount %d", f_mount(&fsi.GetSDFileSystem(), fsi.GetSDPath(), 1));

    writer.Init({hw.AudioSampleRate(), 1, 16});
    writer.OpenFile("ramp.wav");
    hw.StartAudio(Callback);
    while(1)
    {
        writer.Write();
        if(state == kSaving)
        {
            writer.SaveFile();
            files.Fill("/", ".wav");
            for(size_t i = 0; i < files.GetNumFiles(); i++)
                hw.PrintLine("%s, %d bytes", files.GetFileName(i), static_cast<int>(files.GetFileSize(i)));

            loader.Init(table, kFrames + 64);
            loader.SetWaveTableInfo(kFrames, 1);
            hw.PrintLine("table %d", static_cast<int>(loader.Import("ramp.wav")));
            hw.PrintLine("middle %d", static_cast<int>(1000.0f * table[kFrames / 2] + 0.5f));

            hw.PrintLine("play %d", static_cast<int>(player.Init("ramp.wav")));
            player.SetPlaying(true);
            state = kPlaying;
        }
        if(state == kPlaying)
            player.Prepare();
        System::Delay(1);
    }
}
