// Multiplexer, shift registers, character display and colour display.
#include "daisy_seed.h"
#include "dev/oled_ssd1351.h"

using namespace daisy;

DaisySeed                    hw;
ShiftRegister4021<2>         inputs;
ShiftRegister595             outputs;
LcdHD44780                   lcd;
SSD13514WireSpi128x128Driver oled;

void Callback(AudioHandle::InputBuffer, AudioHandle::OutputBuffer, size_t) {}

int main(void)
{
    hw.Init();
    hw.StartLog();

    AdcChannelConfig adc;
    adc.InitMux(seed::A0, 8, seed::D0, seed::D1, seed::D2);
    hw.adc.Init(&adc, 1);
    hw.adc.Start();

    ShiftRegister4021<2>::Config input_config;
    input_config.clk     = seed::D3;
    input_config.latch   = seed::D4;
    input_config.data[0] = seed::D5;
    inputs.Init(input_config);

    Pin output_pins[] = {seed::D22, seed::D21, seed::D20};
    outputs.Init(output_pins, 2);
    outputs.Set(0, true);
    outputs.Set(9, true);
    outputs.Write();

    LcdHD44780::Config lcd_config;
    lcd_config.cursor_on = lcd_config.cursor_blink = false;
    lcd_config.rs = seed::D23;
    lcd_config.en = seed::D13;
    lcd_config.d4 = seed::D14;
    lcd_config.d5 = seed::D16;
    lcd_config.d6 = seed::D17;
    lcd_config.d7 = seed::D18;
    lcd.Init(lcd_config);
    lcd.Clear();
    lcd.SetCursor(0, 0);
    lcd.Print("DaisyBench");
    lcd.SetCursor(1, 3);
    lcd.PrintInt(440);

    SSD13514WireSpi128x128Driver::Config oled_config;
    oled.Init(oled_config);
    oled.SetColorFG(31, 0, 0);
    oled.DrawPixel(3, 4, true);
    oled.SetColorFG(0, 0, 31);
    oled.DrawPixel(127, 127, true);
    oled.Update();

    hw.StartAudio(Callback);
    while(1)
    {
        hw.DelayMs(20);
        inputs.Update();
        int bits = 0;
        for(int i = 0; i < 16; i++)
            bits |= inputs.State(i) << i;
        hw.PrintLine("inputs %d", bits);
        hw.PrintLine("mux %d %d %d",
                     (int)roundf(100.f * hw.adc.GetMuxFloat(0, 0)),
                     (int)roundf(100.f * hw.adc.GetMuxFloat(0, 3)),
                     (int)roundf(100.f * hw.adc.GetMuxFloat(0, 7)));
    }
}
