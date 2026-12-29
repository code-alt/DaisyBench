// Reads every sensor module with libDaisy's own drivers.
#include "daisy_seed.h"
#include "dev/oled_sh1106.h"

using namespace daisy;

DaisySeed            hw;
Mpr121I2C            touch;
Icm20948I2C          motion;
Apds9960I2C          light;
Dps310I2C            pressure;
Tlv493dI2C           magnet;
NeoTrellisI2C        grid;
Mcp23017             expander;
DotStarSpi           strip;
SH1106I2c128x64Driver oled;

template <typename Config>
void Wire(Config& config)
{
    config.periph = I2CHandle::Config::Peripheral::I2C_1;
    config.speed  = I2CHandle::Config::Speed::I2C_400KHZ;
    config.scl    = seed::D11;
    config.sda    = seed::D12;
}

void Callback(AudioHandle::InputBuffer, AudioHandle::OutputBuffer, size_t) {}

/** The text would not fit into one with everything. */
void Print(const char* name, float a, float b, float c)
{
    hw.PrintLine("%s %d %d %d", name, (int)roundf(a), (int)roundf(b), (int)roundf(c));
}

int main(void)
{
    hw.Init();
    hw.StartLog();

    Mpr121I2C::Config touch_config;
    Wire(touch_config.transport_config);
    Icm20948I2C::Config motion_config;
    Wire(motion_config.transport_config);
    Apds9960I2C::Config light_config;
    Wire(light_config.transport_config);
    light_config.gesture_mode = light_config.prox_mode = light_config.color_mode = true;
    Dps310I2C::Config pressure_config;
    Wire(pressure_config.transport_config);
    Tlv493dI2C::Config magnet_config;
    Wire(magnet_config.transport_config);
    NeoTrellisI2C::Config grid_config;
    Wire(grid_config.transport_config);
    Wire(grid_config.pixels_conf.transport_config);
    grid_config.pixels_conf.output_pin = 3;
    grid_config.pixels_conf.numLEDs    = 16;
    grid_config.pixels_conf.type       = NEO_GRB + NEO_KHZ800;

    hw.PrintLine("touch init %d", (int)touch.Init(touch_config));
    hw.PrintLine("motion init %d", (int)motion.Init(motion_config));
    hw.PrintLine("compass id %d", (int)motion.GetMagId());
    motion.SetupMag();
    // SetupMag() mistakes the compass for a failure, so finish what it leaves out.
    motion.SetBank(3);
    motion.Write8(0x03, 0x8c);
    motion.Write8(0x04, 0x10);
    motion.Write8(0x05, 0x89);
    motion.SetBank(0);
    hw.PrintLine("light init %d", (int)light.Init(light_config));
    hw.PrintLine("pressure init %d", (int)pressure.Init(pressure_config));
    hw.PrintLine("magnet init %d", (int)magnet.Init(magnet_config));
    hw.PrintLine("grid init %d", (int)grid.Init(grid_config));
    for(int x = 0; x < 4; x++)
        for(int y = 0; y < 4; y++)
        {
            grid.ActivateKey(x, y, NeoTrellisI2C::RISING, true);
            grid.ActivateKey(x, y, NeoTrellisI2C::FALLING, true);
        }

    expander.Init();
    expander.PortMode(MCPPort::A, 0x00, 0x00);
    expander.PortMode(MCPPort::B, 0xff, 0xff);
    expander.WritePort(MCPPort::A, 0x01);

    DotStarSpi::Config strip_config;
    strip_config.Defaults();
    strip_config.num_pixels = 3;
    strip.Init(strip_config);
    strip.SetAllGlobalBrightness(31);
    strip.SetPixelColor(0, 255, 0, 0);
    strip.SetPixelColor(2, 0, 128, 255);
    strip.Show();

    SH1106I2c128x64Driver::Config oled_config;
    oled.Init(oled_config);
    oled.Fill(false);
    oled.DrawPixel(0, 0, true);
    oled.DrawPixel(127, 63, true);
    oled.Update();

    hw.StartAudio(Callback);
    while(1)
    {
        hw.DelayMs(20);
        hw.PrintLine("touched %d", (int)touch.Touched());

        motion.Process();
        auto accel = motion.GetAccelVect();
        auto gyro  = motion.GetGyroVect();
        auto mag   = motion.GetMagVect();
        Print("accel", 100.f * accel.x / 9.80665f, 100.f * accel.y / 9.80665f, 100.f * accel.z / 9.80665f);
        Print("gyro", gyro.x * 57.29578f, gyro.y * 57.29578f, gyro.z * 57.29578f);
        Print("mag", mag.x, mag.y, mag.z);
        Print("motion temperature", motion.GetTemp(), 0.f, 0.f);

        Print("light", light.ReadProximity(), light.GetColorDataRed(), light.GetColorDataClear());
        if(int gesture = light.ReadGesture())
            hw.PrintLine("gesture %d", gesture);

        pressure.Process();
        Print("pressure", pressure.GetPressure(), pressure.GetTemperature(), 0.f);
        magnet.UpdateData();
        Print("magnet", magnet.GetX(), magnet.GetY(), magnet.GetZ());
        Print("magnet temperature", magnet.GetTemp(), 0.f, 0.f);

        grid.Process();
        for(int key = 0; key < 16; key++)
        {
            if(grid.GetRising(key))
            {
                hw.PrintLine("key %d", key);
                grid.pixels.SetPixelColor(key, 200, 100, 50);
                grid.pixels.Show();
            }
            if(grid.GetFalling(key))
                hw.PrintLine("key %d released", key);
        }
        hw.PrintLine("port %d", (int)expander.ReadPort(MCPPort::B));
    }
}
